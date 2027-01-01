//! Folder-level scan snapshots and disk-growth comparisons.

use crate::analyze::{NodeId, Tree};
use crate::{util, win};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::fs;
use std::path::Path;

const SNAPSHOT_VERSION: u32 = 1;
const MIN_SNAPSHOT_BYTES: u64 = 1024 * 1024;
// Folders with 0 < size < 1 MiB are absent from snapshots, which is why MIN is 10x the threshold.
const MIN_CHANGE_BYTES: i128 = 10 * 1024 * 1024;
pub const MAX_SNAPSHOTS_PER_ROOT: usize = 10;
const MAX_CHANGE_ROWS: usize = 200;

/// Compact pre-order folder snapshot saved after a full Analyze scan.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Snapshot {
    pub version: u32,
    pub root: String,
    pub mode: String,
    pub taken_ms: i64,
    pub folders: Vec<(u16, String, u64)>,
}

/// Summary entry returned when listing saved snapshots.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SnapshotInfo {
    pub id: String,
    pub taken_ms: i64,
}

/// Classification of a folder change between a snapshot and the current tree.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum ChangeKind {
    New,
    Removed,
    Grown,
    Shrunk,
}

/// One non-overlapping folder change row.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ChangeRow {
    pub id: Option<NodeId>,
    pub path: String,
    pub kind: ChangeKind,
    pub delta: i64,
    pub before: u64,
    pub after: u64,
}

/// Comparison between a saved snapshot and a scanned [`Tree`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Comparison {
    pub taken_ms: i64,
    pub before_bytes: u64,
    pub after_bytes: u64,
    pub rows: Vec<ChangeRow>,
}

/// Return the scan mode label for `tree`.
#[must_use]
pub fn mode_for(tree: &Tree) -> &'static str {
    if tree.used_mft() {
        "mft"
    } else if win::is_admin() {
        "admin"
    } else {
        "user"
    }
}

fn is_valid_mode(mode: &str) -> bool {
    matches!(mode, "mft" | "admin" | "user")
}

fn norm_root_key(raw: &str) -> String {
    let stripped = util::strip_win_verbatim(&raw.replace('/', "\\"));
    let trimmed = stripped.trim_end_matches('\\');
    if trimmed.len() == 2 && trimmed.as_bytes()[1] == b':' {
        format!("{trimmed}\\").to_ascii_lowercase()
    } else {
        trimmed.to_ascii_lowercase()
    }
}

fn fnv1a_64(bytes: &[u8]) -> u64 {
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    for &b in bytes {
        hash ^= u64::from(b);
        hash = hash.wrapping_mul(0x0100_0000_01b3);
    }
    hash
}

fn root_hash_hex(root: &str) -> String {
    let norm = norm_root_key(root);
    format!("{:016x}", fnv1a_64(norm.as_bytes()))
}

fn snapshot_filename(taken_ms: i64, root: &str, mode: &str) -> String {
    format!("{taken_ms}-{}-{mode}.json", root_hash_hex(root))
}

fn parse_filename(name: &str) -> Option<(i64, &str, &str)> {
    if name.contains('/') || name.contains('\\') || name.contains("..") {
        return None;
    }
    let stem = name.strip_suffix(".json")?;
    let mut parts = stem.split('-');
    let ts_str = parts.next()?;
    let hash = parts.next()?;
    let mode = parts.next()?;
    if parts.next().is_some() {
        return None;
    }
    if ts_str.is_empty() || !ts_str.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    let taken_ms = ts_str.parse::<i64>().ok()?;
    if hash.len() != 16
        || !hash
            .bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
    {
        return None;
    }
    if !is_valid_mode(mode) {
        return None;
    }
    Some((taken_ms, hash, mode))
}

/// Build a pre-order folder snapshot from `tree` iteratively.
#[must_use]
pub fn build(tree: &Tree, taken_ms: i64) -> Snapshot {
    let root_id = tree.root();
    let root = tree.canon_root().to_string_lossy().into_owned();
    let mode = mode_for(tree).to_string();
    let mut folders = Vec::new();
    let mut child_buf = Vec::new();

    if let Some((root_name, root_alloc)) = tree.dir_allocated(root_id) {
        let mut stack: Vec<(u16, NodeId, String, u64)> =
            vec![(0, root_id, root_name.to_string(), root_alloc)];
        while let Some((depth, id, name, allocated)) = stack.pop() {
            if depth > 0 && allocated < MIN_SNAPSHOT_BYTES {
                continue;
            }
            folders.push((depth, name, allocated));
            if depth == u16::MAX || allocated < MIN_SNAPSHOT_BYTES {
                continue;
            }
            child_buf.clear();
            tree.push_child_dirs(id, &mut child_buf);
            let next_depth = depth + 1;
            let mut qualifying = Vec::new();
            for cid in child_buf.drain(..) {
                if let Some((cname, calloc)) = tree.dir_allocated(cid)
                    && calloc >= MIN_SNAPSHOT_BYTES
                {
                    qualifying.push((cname.to_string(), cid, calloc));
                }
            }
            qualifying.sort_by(|a, b| b.2.cmp(&a.2).then_with(|| a.0.cmp(&b.0)));
            for (cname, cid, calloc) in qualifying.into_iter().rev() {
                stack.push((next_depth, cid, cname, calloc));
            }
        }
    }

    Snapshot {
        version: SNAPSHOT_VERSION,
        root,
        mode,
        taken_ms,
        folders,
    }
}

/// Atomically save `snapshot` in `dir` and prune old snapshots for the same root and mode.
///
/// # Errors
///
/// Returns an error message if the snapshot cannot be serialized, written, or renamed.
pub fn save(dir: &Path, snapshot: &Snapshot) -> Result<(), String> {
    if !is_valid_mode(&snapshot.mode) {
        return Err(format!("invalid snapshot mode: {}", snapshot.mode));
    }
    if snapshot.taken_ms < 0 {
        return Err(format!("invalid snapshot timestamp: {}", snapshot.taken_ms));
    }
    fs::create_dir_all(dir).map_err(|e| format!("mkdir {}: {e}", dir.display()))?;

    let hash = root_hash_hex(&snapshot.root);
    let name = snapshot_filename(snapshot.taken_ms, &snapshot.root, &snapshot.mode);
    let target = dir.join(&name);
    let tmp = dir.join(format!(".{name}.{}.tmp", std::process::id()));

    let bytes = serde_json::to_vec(snapshot).map_err(|e| e.to_string())?;
    let write_res = fs::write(&tmp, &bytes).and_then(|()| fs::rename(&tmp, &target));
    if let Err(e) = write_res {
        let _ = fs::remove_file(&tmp);
        return Err(format!("write {}: {e}", target.display()));
    }

    prune_matching(dir, &hash, &snapshot.mode);
    Ok(())
}

fn prune_matching(dir: &Path, hash: &str, mode: &str) {
    let Ok(rd) = fs::read_dir(dir) else {
        return;
    };
    let mut entries: Vec<(i64, String)> = Vec::new();
    for entry in rd.flatten() {
        let Ok(file_name) = entry.file_name().into_string() else {
            continue;
        };
        if let Some((taken_ms, e_hash, e_mode)) = parse_filename(&file_name)
            && e_hash == hash
            && e_mode == mode
        {
            entries.push((taken_ms, file_name));
        }
    }
    entries.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| b.1.cmp(&a.1)));
    for (_, old_name) in entries.into_iter().skip(MAX_SNAPSHOTS_PER_ROOT) {
        let _ = fs::remove_file(dir.join(old_name));
    }
}

/// List snapshots matching `root` and `mode` in `dir`, newest first.
#[must_use]
pub fn list(dir: &Path, root: &str, mode: &str) -> Vec<SnapshotInfo> {
    if !is_valid_mode(mode) {
        return Vec::new();
    }
    let Ok(rd) = fs::read_dir(dir) else {
        return Vec::new();
    };
    let target_hash = root_hash_hex(root);
    let mut out = Vec::new();
    for entry in rd.flatten() {
        let Ok(file_name) = entry.file_name().into_string() else {
            continue;
        };
        if let Some((taken_ms, hash, e_mode)) = parse_filename(&file_name)
            && hash == target_hash
            && e_mode == mode
        {
            out.push(SnapshotInfo {
                id: file_name,
                taken_ms,
            });
        }
    }
    out.sort_by(|a, b| b.taken_ms.cmp(&a.taken_ms).then_with(|| b.id.cmp(&a.id)));
    out
}

/// Load and validate snapshot `id` from `dir`.
///
/// # Errors
///
/// Returns an error message when the id is invalid, the file is unreadable or corrupt,
/// the version/root/mode do not match, or folder depths jump invalidly.
pub fn load(
    dir: &Path,
    id: &str,
    expected_root: &str,
    expected_mode: &str,
) -> Result<Snapshot, String> {
    let Some((_, _, file_mode)) = parse_filename(id) else {
        return Err("Invalid snapshot id.".to_string());
    };
    if file_mode != expected_mode {
        return Err("Snapshot scan mode does not match current scan.".to_string());
    }
    let path = dir.join(id);
    let bytes = fs::read(&path).map_err(|e| format!("Could not read snapshot: {e}"))?;
    let snapshot: Snapshot =
        serde_json::from_slice(&bytes).map_err(|e| format!("Corrupt snapshot file: {e}"))?;

    if snapshot.version != SNAPSHOT_VERSION {
        return Err(format!(
            "Unsupported snapshot version: {}",
            snapshot.version
        ));
    }
    if !util::win_paths_eq(&snapshot.root, expected_root) {
        return Err("Snapshot root does not match current scan.".to_string());
    }
    if snapshot.mode != expected_mode {
        return Err("Snapshot scan mode does not match current scan.".to_string());
    }
    validate_depths(&snapshot.folders)?;
    Ok(snapshot)
}

fn validate_depths(folders: &[(u16, String, u64)]) -> Result<(), String> {
    let mut prev_depth: Option<u16> = None;
    for &(depth, _, _) in folders {
        match prev_depth {
            None => {
                if depth != 0 {
                    return Err("Corrupt snapshot: first folder depth must be 0.".to_string());
                }
            }
            Some(prev) => {
                if depth == 0 || depth > prev.saturating_add(1) {
                    return Err("Corrupt snapshot: invalid folder depth jump.".to_string());
                }
            }
        }
        prev_depth = Some(depth);
    }
    Ok(())
}

struct SnapNode {
    name: String,
    allocated: u64,
    children: Vec<usize>,
}

fn reconstruct_snap_tree(folders: &[(u16, String, u64)]) -> (Vec<SnapNode>, Option<usize>) {
    let mut nodes: Vec<SnapNode> = Vec::with_capacity(folders.len());
    let mut stack: Vec<usize> = Vec::new();

    for (depth, name, allocated) in folders {
        let d = usize::from(*depth).min(stack.len());
        stack.truncate(d);
        let idx = nodes.len();
        nodes.push(SnapNode {
            name: name.clone(),
            allocated: *allocated,
            children: Vec::new(),
        });
        if let Some(&parent_idx) = stack.last() {
            nodes[parent_idx].children.push(idx);
        }
        stack.push(idx);
    }

    let root = (!nodes.is_empty()).then_some(0);
    (nodes, root)
}

fn join_child_path(parent: &str, name: &str) -> String {
    if parent.is_empty() {
        return name.to_string();
    }
    if parent.ends_with('\\') || parent.ends_with('/') {
        format!("{parent}{name}")
    } else {
        format!("{parent}{}{name}", std::path::MAIN_SEPARATOR)
    }
}

fn clamp_i64(val: i128) -> i64 {
    i64::try_from(val).unwrap_or(if val > 0 { i64::MAX } else { i64::MIN })
}

/// Compare a saved snapshot against the current `tree` without double-counting nested changes.
#[must_use]
pub fn compare(before: &Snapshot, tree: &Tree) -> Comparison {
    let (snap_nodes, snap_root) = reconstruct_snap_tree(&before.folders);
    let root_id = tree.root();
    let root_path = tree.root_path().to_string_lossy().into_owned();
    let before_bytes = snap_root.map_or(0, |idx| snap_nodes[idx].allocated);
    let after_bytes = tree.dir_allocated(root_id).map_or(0, |(_, a)| a);

    let mut rows = Vec::new();
    let mut child_ids = Vec::new();

    if let Some(s_root) = snap_root {
        let mut stack = vec![(s_root, root_id, root_path)];
        while let Some((s_idx, t_id, path)) = stack.pop() {
            let b_alloc = snap_nodes[s_idx].allocated;
            let a_alloc = tree.dir_allocated(t_id).map_or(0, |(_, a)| a);
            let folder_delta = i128::from(a_alloc) - i128::from(b_alloc);

            let mut snap_map: HashMap<String, usize> = HashMap::new();
            for &c_idx in &snap_nodes[s_idx].children {
                snap_map
                    .entry(snap_nodes[c_idx].name.to_ascii_lowercase())
                    .or_insert(c_idx);
            }

            child_ids.clear();
            tree.push_child_dirs(t_id, &mut child_ids);
            let mut explained_sum: i128 = 0;

            for cid in child_ids.drain(..) {
                let Some((cname, c_after)) = tree.dir_allocated(cid) else {
                    continue;
                };
                let key = cname.to_ascii_lowercase();
                let child_path = join_child_path(&path, cname);

                if let Some(sc_idx) = snap_map.remove(&key) {
                    let c_before = snap_nodes[sc_idx].allocated;
                    let c_delta = i128::from(c_after) - i128::from(c_before);
                    if c_delta.abs() >= MIN_CHANGE_BYTES {
                        explained_sum += c_delta;
                        stack.push((sc_idx, cid, child_path));
                    }
                } else {
                    let c_delta = i128::from(c_after);
                    if c_delta >= MIN_CHANGE_BYTES {
                        explained_sum += c_delta;
                        rows.push(ChangeRow {
                            id: Some(cid),
                            path: child_path,
                            kind: ChangeKind::New,
                            delta: clamp_i64(c_delta),
                            before: 0,
                            after: c_after,
                        });
                    }
                }
            }

            for sc_idx in snap_map.into_values() {
                let sc = &snap_nodes[sc_idx];
                let c_before = sc.allocated;
                let c_delta = -i128::from(c_before);
                if c_delta.abs() >= MIN_CHANGE_BYTES {
                    explained_sum += c_delta;
                    rows.push(ChangeRow {
                        id: None,
                        path: join_child_path(&path, &sc.name),
                        kind: ChangeKind::Removed,
                        delta: clamp_i64(c_delta),
                        before: c_before,
                        after: 0,
                    });
                }
            }

            let remainder = folder_delta - explained_sum;
            if remainder.abs() >= MIN_CHANGE_BYTES {
                rows.push(ChangeRow {
                    id: Some(t_id),
                    path,
                    kind: if remainder > 0 {
                        ChangeKind::Grown
                    } else {
                        ChangeKind::Shrunk
                    },
                    delta: clamp_i64(remainder),
                    before: b_alloc,
                    after: a_alloc,
                });
            }
        }
    }

    rows.sort_by(|a, b| {
        b.delta
            .unsigned_abs()
            .cmp(&a.delta.unsigned_abs())
            .then_with(|| a.path.cmp(&b.path))
    });
    rows.truncate(MAX_CHANGE_ROWS);

    Comparison {
        taken_ms: before.taken_ms,
        before_bytes,
        after_bytes,
        rows,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::analyze::{self, NodeSpec};
    use std::path::PathBuf;
    use std::sync::atomic::AtomicBool;
    use std::time::{SystemTime, UNIX_EPOCH};

    const MIB: u64 = 1024 * 1024;

    struct TempDirGuard(PathBuf);

    impl TempDirGuard {
        fn new(tag: &str) -> Self {
            let nanos = SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .map_or(0, |d| d.as_nanos());
            let dir = std::env::temp_dir().join(format!(
                "cleania_history_{tag}_{}_{nanos}",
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

    fn make_tree(root: &str, dirs: &[(&str, &str, u64)]) -> Tree {
        // dirs: (parent_rel, name, direct_file_allocated_bytes)
        // parent_rel "" means root.
        let mut children_map: HashMap<String, Vec<String>> = HashMap::new();
        let mut direct_map: HashMap<String, u64> = HashMap::new();
        for &(parent, name, direct_bytes) in dirs {
            let child_key = if parent.is_empty() {
                name.to_string()
            } else {
                format!("{parent}/{name}")
            };
            children_map
                .entry(parent.to_string())
                .or_default()
                .push(name.to_string());
            direct_map.insert(child_key, direct_bytes);
        }
        analyze::build_tree_bfs(
            PathBuf::from(root),
            NodeSpec {
                name: root.into(),
                size: 0,
                allocated: 0,
                modified: 0,
                is_dir: true,
                cloud: false,
            },
            String::new(),
            dirs.len() * 2 + 1,
            true,
            |key, out| {
                if let Some(list) = children_map.remove(&key) {
                    for name in list {
                        let child_key = if key.is_empty() {
                            name.clone()
                        } else {
                            format!("{key}/{name}")
                        };
                        out.push((
                            NodeSpec {
                                name: name.into_boxed_str(),
                                size: 0,
                                allocated: 0,
                                modified: 0,
                                is_dir: true,
                                cloud: false,
                            },
                            child_key,
                        ));
                    }
                }
                if let Some(&bytes) = direct_map.get(&key)
                    && bytes > 0
                {
                    out.push((
                        NodeSpec {
                            name: "blob.bin".into(),
                            size: bytes,
                            allocated: bytes,
                            modified: 0,
                            is_dir: false,
                            cloud: false,
                        },
                        String::new(),
                    ));
                }
            },
        )
        .unwrap()
    }

    #[test]
    fn test_save_list_load_round_trip() {
        let dir = TempDirGuard::new("rt");
        let tree = make_tree(
            r"C:\",
            &[
                ("", "Users", 5 * MIB),
                ("Users", "Tiny", 512 * 1024),
                ("Users", "Videos", 20 * MIB),
            ],
        );
        let snap = build(&tree, 1_700_000_000_000);
        // Tiny (512 KiB) must be omitted; root, Users, Videos remain.
        assert_eq!(snap.folders.len(), 3);
        assert_eq!(snap.mode, "mft");

        save(&dir.0, &snap).unwrap();
        let listed = list(&dir.0, r"c:/", "mft");
        assert_eq!(listed.len(), 1);
        assert_eq!(listed[0].taken_ms, 1_700_000_000_000);

        let loaded = load(&dir.0, &listed[0].id, r"C:\", "mft").unwrap();
        assert_eq!(loaded, snap);
    }

    #[test]
    fn test_prune_keeps_newest_ten_and_leaves_others() {
        let dir = TempDirGuard::new("prune");
        fs::write(dir.0.join("foreign.json"), b"{}").unwrap();
        fs::write(dir.0.join("notes.txt"), b"hi").unwrap();

        for i in 0..12_i64 {
            let snap = Snapshot {
                version: 1,
                root: r"C:\".into(),
                mode: "mft".into(),
                taken_ms: 1_000 + i,
                folders: vec![(0, r"C:\".into(), 20 * MIB)],
            };
            save(&dir.0, &snap).unwrap();
        }
        // Different root and different mode snapshots must stay untouched.
        save(
            &dir.0,
            &Snapshot {
                version: 1,
                root: r"D:\".into(),
                mode: "mft".into(),
                taken_ms: 500,
                folders: vec![(0, r"D:\".into(), 20 * MIB)],
            },
        )
        .unwrap();
        save(
            &dir.0,
            &Snapshot {
                version: 1,
                root: r"C:\".into(),
                mode: "user".into(),
                taken_ms: 500,
                folders: vec![(0, r"C:\".into(), 20 * MIB)],
            },
        )
        .unwrap();

        let c_mft = list(&dir.0, r"C:\", "mft");
        assert_eq!(c_mft.len(), 10);
        assert_eq!(c_mft[0].taken_ms, 1_011);
        assert_eq!(c_mft[9].taken_ms, 1_002);

        assert_eq!(list(&dir.0, r"D:\", "mft").len(), 1);
        assert_eq!(list(&dir.0, r"C:\", "user").len(), 1);
        assert!(dir.0.join("foreign.json").exists());
        assert!(dir.0.join("notes.txt").exists());
    }

    #[test]
    fn test_load_rejects_bad_ids_corrupt_version_and_depth_jumps() {
        let dir = TempDirGuard::new("reject");
        assert!(load(&dir.0, r"..\x", r"C:\", "mft").is_err());
        assert!(load(&dir.0, "a/b.json", r"C:\", "mft").is_err());
        assert!(load(&dir.0, "not-a-snapshot.json", r"C:\", "mft").is_err());

        let hash = root_hash_hex(r"C:\");
        let bad_json_id = format!("100-{hash}-mft.json");
        fs::write(dir.0.join(&bad_json_id), b"{not json").unwrap();
        assert!(load(&dir.0, &bad_json_id, r"C:\", "mft").is_err());

        let bad_ver_id = format!("101-{hash}-mft.json");
        let bad_ver = Snapshot {
            version: 2,
            root: r"C:\".into(),
            mode: "mft".into(),
            taken_ms: 101,
            folders: vec![(0, r"C:\".into(), 20 * MIB)],
        };
        fs::write(
            dir.0.join(&bad_ver_id),
            serde_json::to_vec(&bad_ver).unwrap(),
        )
        .unwrap();
        assert!(load(&dir.0, &bad_ver_id, r"C:\", "mft").is_err());

        let bad_depth_id = format!("102-{hash}-mft.json");
        let bad_depth = Snapshot {
            version: 1,
            root: r"C:\".into(),
            mode: "mft".into(),
            taken_ms: 102,
            folders: vec![(0, r"C:\".into(), 20 * MIB), (2, "Jump".into(), 10 * MIB)],
        };
        fs::write(
            dir.0.join(&bad_depth_id),
            serde_json::to_vec(&bad_depth).unwrap(),
        )
        .unwrap();
        assert!(load(&dir.0, &bad_depth_id, r"C:\", "mft").is_err());

        // Mismatched root / mode rejected.
        let good_id = format!("103-{hash}-mft.json");
        let good = Snapshot {
            version: 1,
            root: r"C:\".into(),
            mode: "mft".into(),
            taken_ms: 103,
            folders: vec![(0, r"C:\".into(), 20 * MIB)],
        };
        fs::write(dir.0.join(&good_id), serde_json::to_vec(&good).unwrap()).unwrap();
        assert!(load(&dir.0, &good_id, r"D:\", "mft").is_err());
        assert!(load(&dir.0, &good_id, r"C:\", "user").is_err());
    }

    #[test]
    fn test_compare_variants_and_no_double_counting() {
        let before = Snapshot {
            version: 1,
            root: r"C:\".into(),
            mode: "mft".into(),
            taken_ms: 1_000,
            folders: vec![
                (0, r"C:\".into(), 130 * MIB), // 40 (Deep) + 30 (Old) + 5 (Small) + 55 (root own)
                (1, "Work".into(), 40 * MIB),
                (2, "Deep".into(), 40 * MIB),
                (1, "Old".into(), 30 * MIB),
                (1, "Small".into(), 5 * MIB),
            ],
        };
        // Note: Work -> Deep is lowercase "work"/"deep" to verify case-insensitive matching.
        let after = make_tree(
            r"C:\",
            &[
                ("", "work", 0),
                ("work", "deep", 65 * MIB), // +25 MiB grown at deepest level
                ("", "Fresh", 30 * MIB),    // +30 MiB new
                ("", "small", 9 * MIB),     // +4 MiB below threshold
                ("", "KeepFiles", 0),
                ("KeepFiles", "sub", 0),
            ],
        );
        let cmp = compare(&before, &after);
        assert_eq!(cmp.taken_ms, 1_000);
        // Check rows: Deep (+25), Fresh (+30), Old (-30), root own remainder (0 - 55 = -55).
        let find = |needle: &str| cmp.rows.iter().find(|r| r.path.ends_with(needle));
        assert_eq!(find("deep").unwrap().kind, ChangeKind::Grown);
        assert_eq!(find("deep").unwrap().delta, (25 * MIB) as i64);
        assert!(find("deep").unwrap().id.is_some());

        assert_eq!(find("Fresh").unwrap().kind, ChangeKind::New);
        assert_eq!(find("Fresh").unwrap().delta, (30 * MIB) as i64);
        assert!(find("Fresh").unwrap().id.is_some());

        assert_eq!(find("Old").unwrap().kind, ChangeKind::Removed);
        assert_eq!(find("Old").unwrap().delta, -((30 * MIB) as i64));
        assert!(find("Old").unwrap().id.is_none());

        assert!(find("small").is_none());

        // Root itself gets shrunk remainder = total_delta - explained_deltas = (-55 own) + (+4 small).
        let root_row = cmp.rows.iter().find(|r| r.id == Some(0)).unwrap();
        assert_eq!(root_row.kind, ChangeKind::Shrunk);
        assert_eq!(root_row.delta, -((51 * MIB) as i64));

        // No double counting: sum of row deltas differs from total delta only by parts < MIN.
        let sum_rows: i128 = cmp.rows.iter().map(|r| i128::from(r.delta)).sum();
        let total_delta = i128::from(cmp.after_bytes) - i128::from(cmp.before_bytes);
        assert!((total_delta - sum_rows).abs() < MIN_CHANGE_BYTES);

        // Also ensure real scanned tree works with build/compare.
        let dir = TempDirGuard::new("scan_cmp");
        fs::write(dir.0.join("a.bin"), vec![0u8; 4096]).unwrap();
        let cancel = AtomicBool::new(false);
        let scanned = analyze::scan(&dir.0, &cancel, |_| {}).unwrap();
        let snap = build(&scanned, 2_000);
        assert_eq!(compare(&snap, &scanned).rows, vec![]);
    }
}
