//! WizTree-style in-memory disk analyzer, query engine, duplicate finder, and guarded deleter.

use crate::util;
use rayon::prelude::*;
use serde::Serialize;
use std::cmp::Reverse;
use std::collections::{BinaryHeap, HashMap, VecDeque};
use std::fs::{self, Metadata};
use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::time::{Instant, SystemTime, UNIX_EPOCH};

/// Identifier of a node inside a scanned [`Tree`].
pub type NodeId = u32;

const NO_PARENT: NodeId = u32::MAX;
const FLAG_DIR: u8 = 1 << 0;
const FLAG_REMOVED: u8 = 1 << 1;
pub(crate) const PROGRESS_INTERVAL_MS: u64 = 100;
const CANCEL_CHECK_STRIDE: usize = 256;
const PROGRESS_FLUSH_STRIDE: usize = 4096;
const PARTIAL_HASH_BYTES: usize = 64 * 1024;
const HASH_BUF_BYTES: usize = 64 * 1024;
const CANCELLED_ERR: &str = "scan cancelled";

/// Progress snapshot emitted while scanning a directory tree.
#[derive(Debug, Clone, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ScanProgress {
    /// Number of files visited so far.
    pub files: u64,
    /// Number of directories visited so far.
    pub dirs: u64,
    /// Cumulative logical bytes visited so far.
    pub bytes: u64,
    /// Directory path currently being scanned.
    pub current: String,
}

/// Summary view of a single file or directory node.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct NodeView {
    /// Arena identifier of this node.
    pub id: NodeId,
    /// Entry name, or the full root path as given for the root node.
    pub name: String,
    /// Whether this node is a directory.
    pub is_dir: bool,
    /// Logical byte size; directories hold the sum of all descendants.
    pub size: u64,
    /// Recursive file count (`1` for a file).
    pub files: u64,
    /// Recursive subdirectory count (`0` for a file).
    pub dirs: u64,
    /// Unix timestamp in milliseconds; directories hold newest descendant or own mtime.
    pub modified: i64,
    /// Whether this node currently has any non-removed direct children.
    pub has_children: bool,
    /// Lowercase file extension without dot (`""` for dirs or extensionless files).
    pub ext: String,
}

/// Node view paired with its full reconstructed filesystem path.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct FileView {
    /// Underlying node metadata.
    #[serde(flatten)]
    pub node: NodeView,
    /// Reconstructed full path string.
    pub path: String,
}

/// Recursive treemap node capped by depth and minimum byte size.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TreemapNode {
    /// Arena identifier of this node.
    pub id: NodeId,
    /// Entry name.
    pub name: String,
    /// Logical byte size.
    pub size: u64,
    /// Whether this node is a directory.
    pub is_dir: bool,
    /// Lowercase file extension without dot.
    pub ext: String,
    /// Qualifying child nodes sorted by size descending.
    pub children: Vec<TreemapNode>,
}

/// Aggregated byte total and file count for one file extension.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ExtStat {
    /// Lowercase extension without dot (`""` for files without an extension).
    pub ext: String,
    /// Total logical bytes across matching files.
    pub bytes: u64,
    /// Number of matching files.
    pub files: u64,
}

/// Group of duplicate files sharing identical size and BLAKE3 digest.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DupGroup {
    /// Logical byte size of each file in the group.
    pub size: u64,
    /// Full BLAKE3 hex digest shared by all files in the group.
    pub hash: String,
    /// Duplicate files sorted by path.
    pub files: Vec<FileView>,
}

/// Progress snapshot emitted while hashing candidate duplicate files.
#[derive(Debug, Clone, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DupProgress {
    /// Candidate bytes processed so far.
    pub done_bytes: u64,
    /// Total candidate bytes scheduled for hashing.
    pub total_bytes: u64,
    /// Confirmed duplicate groups discovered so far.
    pub groups: u64,
}

#[derive(Debug)]
struct Node {
    name: Box<str>,
    size: u64,
    modified: i64,
    files: u32,
    dirs: u32,
    parent: NodeId,
    first_child: u32,
    child_len: u32,
    ext: u32,
    flags: u8,
}

const _: () = assert!(std::mem::size_of::<Node>() <= 64);

impl Node {
    #[inline]
    fn is_dir(&self) -> bool {
        (self.flags & FLAG_DIR) != 0
    }

    #[inline]
    fn is_removed(&self) -> bool {
        (self.flags & FLAG_REMOVED) != 0
    }

    #[inline]
    fn mark_removed(&mut self) {
        self.flags |= FLAG_REMOVED;
    }

    #[inline]
    fn child_range(&self) -> std::ops::Range<usize> {
        let start = self.first_child as usize;
        start..start.saturating_add(self.child_len as usize)
    }
}

/// In-memory arena tree of scanned files and directories.
#[derive(Debug)]
pub struct Tree {
    root_path: PathBuf,
    nodes: Vec<Node>,
    exts: Vec<Box<str>>,
    used_mft: bool,
}

pub(crate) struct NodeSpec {
    pub(crate) name: Box<str>,
    pub(crate) size: u64,
    pub(crate) modified: i64,
    pub(crate) is_dir: bool,
}

struct RawNode {
    name: Box<str>,
    size: u64,
    modified: i64,
    is_dir: bool,
    children: Box<[RawNode]>,
}

struct ScanReporter<'a, F> {
    files: AtomicU64,
    dirs: AtomicU64,
    bytes: AtomicU64,
    start: Instant,
    last_ms: AtomicU64,
    emit_lock: Mutex<()>,
    on_progress: &'a F,
}

impl<'a, F: Fn(&ScanProgress) + Sync> ScanReporter<'a, F> {
    fn new(on_progress: &'a F) -> Self {
        Self {
            files: AtomicU64::new(0),
            dirs: AtomicU64::new(0),
            bytes: AtomicU64::new(0),
            start: Instant::now(),
            last_ms: AtomicU64::new(0),
            emit_lock: Mutex::new(()),
            on_progress,
        }
    }

    fn add(&self, files: u64, dirs: u64, bytes: u64, current: &Path) {
        let total_files = self.files.fetch_add(files, Ordering::Relaxed) + files;
        let total_dirs = self.dirs.fetch_add(dirs, Ordering::Relaxed) + dirs;
        let total_bytes = self.bytes.fetch_add(bytes, Ordering::Relaxed) + bytes;

        let elapsed_ms = u64::try_from(self.start.elapsed().as_millis()).unwrap_or(u64::MAX);
        let prev = self.last_ms.load(Ordering::Relaxed);
        if elapsed_ms.saturating_sub(prev) < PROGRESS_INTERVAL_MS {
            return;
        }
        if self
            .last_ms
            .compare_exchange(prev, elapsed_ms, Ordering::Relaxed, Ordering::Relaxed)
            .is_ok()
            && let Ok(_guard) = self.emit_lock.try_lock()
        {
            let snap = ScanProgress {
                files: total_files,
                dirs: total_dirs,
                bytes: total_bytes,
                current: current.to_string_lossy().into_owned(),
            };
            (self.on_progress)(&snap);
        }
    }
}

struct DupReporter<'a, F> {
    done_bytes: AtomicU64,
    total_bytes: u64,
    groups: AtomicU64,
    start: Instant,
    last_ms: AtomicU64,
    emit_lock: Mutex<()>,
    on_progress: &'a F,
}

impl<'a, F: Fn(&DupProgress) + Sync> DupReporter<'a, F> {
    fn new(total_bytes: u64, on_progress: &'a F) -> Self {
        Self {
            done_bytes: AtomicU64::new(0),
            total_bytes,
            groups: AtomicU64::new(0),
            start: Instant::now(),
            last_ms: AtomicU64::new(0),
            emit_lock: Mutex::new(()),
            on_progress,
        }
    }

    fn add_bytes(&self, delta: u64) {
        if delta == 0 {
            return;
        }
        let done =
            (self.done_bytes.fetch_add(delta, Ordering::Relaxed) + delta).min(self.total_bytes);
        self.maybe_emit(done, self.groups.load(Ordering::Relaxed));
    }

    fn inc_groups(&self) {
        let groups = self.groups.fetch_add(1, Ordering::Relaxed) + 1;
        let done = self
            .done_bytes
            .load(Ordering::Relaxed)
            .min(self.total_bytes);
        self.maybe_emit(done, groups);
    }

    fn maybe_emit(&self, done_bytes: u64, groups: u64) {
        let elapsed_ms = u64::try_from(self.start.elapsed().as_millis()).unwrap_or(u64::MAX);
        let prev = self.last_ms.load(Ordering::Relaxed);
        if elapsed_ms.saturating_sub(prev) < PROGRESS_INTERVAL_MS {
            return;
        }
        if self
            .last_ms
            .compare_exchange(prev, elapsed_ms, Ordering::Relaxed, Ordering::Relaxed)
            .is_ok()
            && let Ok(_guard) = self.emit_lock.try_lock()
        {
            let snap = DupProgress {
                done_bytes,
                total_bytes: self.total_bytes,
                groups,
            };
            (self.on_progress)(&snap);
        }
    }
}

fn system_time_to_ms(t: SystemTime) -> i64 {
    match t.duration_since(UNIX_EPOCH) {
        Ok(d) => i64::try_from(d.as_millis()).unwrap_or(i64::MAX),
        Err(e) => {
            let ms = i64::try_from(e.duration().as_millis()).unwrap_or(i64::MAX);
            ms.saturating_neg()
        }
    }
}

fn meta_mtime_ms(meta: &Metadata) -> i64 {
    meta.modified().map(system_time_to_ms).unwrap_or(0)
}

fn extract_ext(name: &str) -> Option<String> {
    let ext = Path::new(name).extension()?.to_str()?;
    if ext.is_empty() {
        return None;
    }
    Some(ext.to_ascii_lowercase())
}

fn intern_ext(
    is_dir: bool,
    name: &str,
    exts: &mut Vec<Box<str>>,
    ext_map: &mut HashMap<Box<str>, u32>,
) -> u32 {
    if is_dir {
        return 0;
    }
    let Some(lower) = extract_ext(name) else {
        return 0;
    };
    if let Some(&id) = ext_map.get(lower.as_str()) {
        return id;
    }
    let Ok(id) = u32::try_from(exts.len()) else {
        return 0;
    };
    let boxed: Box<str> = lower.into_boxed_str();
    exts.push(boxed.clone());
    ext_map.insert(boxed, id);
    id
}

fn scan_dir(
    dir_path: &Path,
    cancel: &AtomicBool,
    prog: &ScanReporter<'_, impl Fn(&ScanProgress) + Sync>,
) -> Result<Box<[RawNode]>, ()> {
    if cancel.load(Ordering::Relaxed) {
        return Err(());
    }
    let Ok(rd) = fs::read_dir(dir_path) else {
        return Ok(Box::new([]));
    };

    let mut entries = Vec::new();
    let mut subdirs: Vec<(PathBuf, Box<str>, i64)> = Vec::new();
    let mut local_files = 0u64;
    let mut local_dirs = 0u64;
    let mut local_bytes = 0u64;
    let mut seen = 0usize;

    for entry in rd.flatten() {
        seen += 1;
        if seen.is_multiple_of(CANCEL_CHECK_STRIDE) && cancel.load(Ordering::Relaxed) {
            return Err(());
        }
        let Ok(meta) = entry.metadata() else {
            continue;
        };
        let name = entry
            .file_name()
            .to_string_lossy()
            .into_owned()
            .into_boxed_str();
        let modified = meta_mtime_ms(&meta);

        if util::is_reparse_or_symlink(&meta) {
            entries.push(RawNode {
                name,
                size: 0,
                modified,
                is_dir: false,
                children: Box::new([]),
            });
            local_files += 1;
        } else if meta.is_dir() {
            subdirs.push((entry.path(), name, modified));
            local_dirs += 1;
        } else {
            let size = meta.len();
            entries.push(RawNode {
                name,
                size,
                modified,
                is_dir: false,
                children: Box::new([]),
            });
            local_files += 1;
            local_bytes = local_bytes.saturating_add(size);
        }

        if seen.is_multiple_of(PROGRESS_FLUSH_STRIDE) {
            prog.add(local_files, local_dirs, local_bytes, dir_path);
            local_files = 0;
            local_dirs = 0;
            local_bytes = 0;
        }
    }

    if local_files > 0 || local_dirs > 0 || local_bytes > 0 {
        prog.add(local_files, local_dirs, local_bytes, dir_path);
    }

    if subdirs.is_empty() {
        return Ok(entries.into_boxed_slice());
    }

    if subdirs.len() == 1 {
        if let Some((path, name, modified)) = subdirs.into_iter().next() {
            let children = scan_dir(&path, cancel, prog)?;
            entries.push(RawNode {
                name,
                size: 0,
                modified,
                is_dir: true,
                children,
            });
        }
        return Ok(entries.into_boxed_slice());
    }

    let dir_nodes: Vec<RawNode> = subdirs
        .into_par_iter()
        .map(|(path, name, modified)| {
            let children = scan_dir(&path, cancel, prog)?;
            Ok(RawNode {
                name,
                size: 0,
                modified,
                is_dir: true,
                children,
            })
        })
        .collect::<Result<Vec<_>, ()>>()?;

    entries.reserve(dir_nodes.len());
    entries.extend(dir_nodes);
    Ok(entries.into_boxed_slice())
}

pub(crate) fn build_tree_bfs<K>(
    root_path: PathBuf,
    root: NodeSpec,
    root_key: K,
    est_nodes: usize,
    used_mft: bool,
    mut push_children: impl FnMut(K, &mut Vec<(NodeSpec, K)>),
) -> Result<Tree, String> {
    let mut nodes = Vec::with_capacity(est_nodes.max(1));
    let mut exts: Vec<Box<str>> = vec![Box::<str>::from("")];
    let mut ext_map: HashMap<Box<str>, u32> = HashMap::new();
    let mut queue: VecDeque<(NodeId, K)> = VecDeque::new();
    let mut child_buf: Vec<(NodeSpec, K)> = Vec::new();

    let root_ext = intern_ext(root.is_dir, &root.name, &mut exts, &mut ext_map);
    let root_flags = if root.is_dir { FLAG_DIR } else { 0 };
    nodes.push(Node {
        name: root.name,
        size: root.size,
        modified: root.modified,
        files: u32::from(!root.is_dir),
        dirs: 0,
        parent: NO_PARENT,
        first_child: 0,
        child_len: 0,
        ext: root_ext,
        flags: root_flags,
    });
    if root.is_dir {
        queue.push_back((0, root_key));
    }

    while let Some((parent_id, key)) = queue.pop_front() {
        child_buf.clear();
        push_children(key, &mut child_buf);
        if child_buf.is_empty() {
            continue;
        }
        let first_child =
            u32::try_from(nodes.len()).map_err(|_| "tree exceeds u32 node limit".to_string())?;
        let child_len = u32::try_from(child_buf.len())
            .map_err(|_| "directory exceeds u32 child limit".to_string())?;
        let parent_node = &mut nodes[parent_id as usize];
        parent_node.first_child = first_child;
        parent_node.child_len = child_len;

        nodes.reserve(child_buf.len());
        for (spec, child_key) in child_buf.drain(..) {
            let id = u32::try_from(nodes.len())
                .map_err(|_| "tree exceeds u32 node limit".to_string())?;
            let ext = intern_ext(spec.is_dir, &spec.name, &mut exts, &mut ext_map);
            let flags = if spec.is_dir { FLAG_DIR } else { 0 };
            nodes.push(Node {
                name: spec.name,
                size: spec.size,
                modified: spec.modified,
                files: u32::from(!spec.is_dir),
                dirs: 0,
                parent: parent_id,
                first_child: 0,
                child_len: 0,
                ext,
                flags,
            });
            if spec.is_dir {
                queue.push_back((id, child_key));
            }
        }
    }

    // BFS layout guarantees every child index > parent index, so a reverse pass aggregates bottom-up.
    for idx in (0..nodes.len()).rev() {
        if !nodes[idx].is_dir() || nodes[idx].child_len == 0 {
            continue;
        }
        let range = nodes[idx].child_range();
        let mut size = 0u64;
        let mut files = 0u32;
        let mut dirs = 0u32;
        let mut newest = i64::MIN;

        for child in &nodes[range] {
            size = size.saturating_add(child.size);
            files = files.saturating_add(child.files);
            dirs = dirs
                .saturating_add(child.dirs)
                .saturating_add(u32::from(child.is_dir()));
            if child.modified > newest {
                newest = child.modified;
            }
        }

        let dir = &mut nodes[idx];
        dir.size = size;
        dir.files = files;
        dir.dirs = dirs;
        dir.modified = newest;
    }

    nodes.shrink_to_fit();
    exts.shrink_to_fit();

    Ok(Tree {
        root_path,
        nodes,
        exts,
        used_mft,
    })
}

fn flatten_and_aggregate(
    root_path: PathBuf,
    root_raw: RawNode,
    est_nodes: usize,
) -> Result<Tree, String> {
    let root_spec = NodeSpec {
        name: root_raw.name,
        size: root_raw.size,
        modified: root_raw.modified,
        is_dir: root_raw.is_dir,
    };
    build_tree_bfs(
        root_path,
        root_spec,
        root_raw.children,
        est_nodes,
        false,
        |children, out| {
            out.reserve(children.len());
            for raw in children.into_vec() {
                out.push((
                    NodeSpec {
                        name: raw.name,
                        size: raw.size,
                        modified: raw.modified,
                        is_dir: raw.is_dir,
                    },
                    raw.children,
                ));
            }
        },
    )
}

/// Walk `root` in parallel and return an aggregated [`Tree`].
///
/// Symlinks, junctions, and reparse points are recorded as 0-byte leaf files and never followed.
/// Unreadable subdirectories are retained as empty directories.
///
/// # Errors
///
/// Returns `Err("scan cancelled")` if `cancel` becomes `true`, or an error string if `root`
/// cannot be accessed or exceeds the `u32` node limit.
pub fn scan(
    root: &Path,
    cancel: &AtomicBool,
    on_progress: impl Fn(&ScanProgress) + Sync,
) -> Result<Tree, String> {
    if cancel.load(Ordering::Relaxed) {
        return Err(CANCELLED_ERR.into());
    }
    #[cfg(windows)]
    if let Some(drive) = crate::mft::volume_root_drive(root) {
        // Store `X:\`, never bare `X:` (drive-relative) or `\\?\X:`, as the tree's root path.
        let volume_root = PathBuf::from(format!(r"{drive}:\"));
        match crate::mft::scan_volume(&volume_root, drive, cancel, &on_progress) {
            Ok(tree) => return Ok(tree),
            Err(crate::mft::MftError::Cancelled) => return Err(CANCELLED_ERR.into()),
            Err(crate::mft::MftError::Fallback(_)) => {}
        }
    }
    let meta =
        fs::symlink_metadata(root).map_err(|e| format!("cannot access {}: {e}", root.display()))?;
    let root_name = root.to_string_lossy().into_owned().into_boxed_str();
    let root_mtime = meta_mtime_ms(&meta);

    if util::is_reparse_or_symlink(&meta) {
        let raw = RawNode {
            name: root_name,
            size: 0,
            modified: root_mtime,
            is_dir: false,
            children: Box::new([]),
        };
        return flatten_and_aggregate(root.to_path_buf(), raw, 1);
    }

    if !meta.is_dir() {
        let raw = RawNode {
            name: root_name,
            size: meta.len(),
            modified: root_mtime,
            is_dir: false,
            children: Box::new([]),
        };
        return flatten_and_aggregate(root.to_path_buf(), raw, 1);
    }

    let reporter = ScanReporter::new(&on_progress);
    let children = scan_dir(root, cancel, &reporter).map_err(|()| CANCELLED_ERR.to_string())?;
    if cancel.load(Ordering::Relaxed) {
        return Err(CANCELLED_ERR.into());
    }

    let est = reporter
        .files
        .load(Ordering::Relaxed)
        .saturating_add(reporter.dirs.load(Ordering::Relaxed))
        .saturating_add(1);
    let est_nodes = usize::try_from(est).unwrap_or(0);

    let root_raw = RawNode {
        name: root_name,
        size: 0,
        modified: root_mtime,
        is_dir: true,
        children,
    };
    flatten_and_aggregate(root.to_path_buf(), root_raw, est_nodes)
}

fn contains_ascii_icase(haystack: &str, needle_lower: &[u8]) -> bool {
    if needle_lower.is_empty() {
        return true;
    }
    haystack.as_bytes().windows(needle_lower.len()).any(|w| {
        w.iter()
            .zip(needle_lower)
            .all(|(&a, &b)| a.to_ascii_lowercase() == b)
    })
}

impl Tree {
    /// Return the arena ID of the root node.
    #[must_use]
    pub fn root(&self) -> NodeId {
        0
    }

    /// Return the original root filesystem path.
    #[must_use]
    pub fn root_path(&self) -> &Path {
        &self.root_path
    }

    /// Whether this tree came from reading the NTFS MFT directly.
    #[must_use]
    pub fn used_mft(&self) -> bool {
        self.used_mft
    }

    #[inline]
    fn get_live(&self, id: NodeId) -> Option<&Node> {
        let node = self.nodes.get(id as usize)?;
        (!node.is_removed()).then_some(node)
    }

    #[inline]
    fn ext_str(&self, ext_id: u32) -> &str {
        self.exts.get(ext_id as usize).map_or("", |s| s.as_ref())
    }

    fn node_view(&self, id: NodeId, node: &Node) -> NodeView {
        NodeView {
            id,
            name: node.name.to_string(),
            is_dir: node.is_dir(),
            size: node.size,
            files: u64::from(node.files),
            dirs: u64::from(node.dirs),
            modified: node.modified,
            has_children: node.is_dir() && (node.files > 0 || node.dirs > 0),
            ext: self.ext_str(node.ext).to_string(),
        }
    }

    fn file_view(&self, id: NodeId) -> Option<FileView> {
        let node = self.get_live(id)?;
        let path = self.path(id)?;
        Some(FileView {
            node: self.node_view(id, node),
            path: path.to_string_lossy().into_owned(),
        })
    }

    /// Return a [`NodeView`] for `id`, or `None` if unknown or removed.
    #[must_use]
    pub fn view(&self, id: NodeId) -> Option<NodeView> {
        let node = self.get_live(id)?;
        Some(self.node_view(id, node))
    }

    /// Return live direct children of `id`, sorted by size descending then name ascending.
    #[must_use]
    pub fn children(&self, id: NodeId) -> Vec<NodeView> {
        let Some(parent) = self.get_live(id) else {
            return Vec::new();
        };
        if !parent.is_dir() || parent.child_len == 0 {
            return Vec::new();
        }
        let range = parent.child_range();
        let mut out = Vec::with_capacity(range.len());
        for cid in range {
            let node = &self.nodes[cid];
            if !node.is_removed() {
                out.push(self.node_view(cid as NodeId, node));
            }
        }
        out.sort_by(|a, b| b.size.cmp(&a.size).then_with(|| a.name.cmp(&b.name)));
        out
    }

    /// Return the breadcrumb chain from root to `id` inclusive.
    #[must_use]
    pub fn ancestors(&self, id: NodeId) -> Vec<NodeView> {
        if self.get_live(id).is_none() {
            return Vec::new();
        }
        let mut chain = Vec::new();
        let mut cur = id;
        while cur != NO_PARENT {
            let Some(node) = self.nodes.get(cur as usize) else {
                break;
            };
            chain.push(self.node_view(cur, node));
            cur = node.parent;
        }
        chain.reverse();
        chain
    }

    /// Reconstruct the full filesystem path for `id`, or `None` if unknown or removed.
    #[must_use]
    pub fn path(&self, id: NodeId) -> Option<PathBuf> {
        self.get_live(id)?;
        if id == 0 {
            return Some(self.root_path.clone());
        }
        let mut segs: Vec<&str> = Vec::new();
        let mut cur = id;
        while cur != 0 && cur != NO_PARENT {
            let node = self.nodes.get(cur as usize)?;
            segs.push(&node.name);
            cur = node.parent;
        }
        let mut path = self.root_path.clone();
        for seg in segs.into_iter().rev() {
            path.push(seg);
        }
        Some(path)
    }

    /// Build a recursive treemap rooted at `id`, pruning children smaller than `min_bytes`.
    #[must_use]
    pub fn treemap(&self, id: NodeId, max_depth: u8, min_bytes: u64) -> Option<TreemapNode> {
        self.get_live(id)?;
        Some(self.build_treemap(id, max_depth, min_bytes))
    }

    fn build_treemap(&self, id: NodeId, depth_left: u8, min_bytes: u64) -> TreemapNode {
        let node = &self.nodes[id as usize];
        let children = if depth_left == 0 || !node.is_dir() || node.child_len == 0 {
            Vec::new()
        } else {
            let mut kids = Vec::new();
            for cid in node.child_range() {
                let child = &self.nodes[cid];
                if !child.is_removed() && child.size >= min_bytes {
                    kids.push(self.build_treemap(cid as NodeId, depth_left - 1, min_bytes));
                }
            }
            kids.sort_by(|a, b| b.size.cmp(&a.size).then_with(|| a.name.cmp(&b.name)));
            kids
        };
        TreemapNode {
            id,
            name: node.name.to_string(),
            size: node.size,
            is_dir: node.is_dir(),
            ext: self.ext_str(node.ext).to_string(),
            children,
        }
    }

    fn lookup_ext_id(&self, ext: &str) -> Option<u32> {
        let norm = ext.trim_start_matches('.').to_ascii_lowercase();
        self.exts
            .iter()
            .position(|e| e.as_ref() == norm.as_str())
            .and_then(|idx| u32::try_from(idx).ok())
    }

    /// Return up to `limit` largest files under `under`, optionally filtered by extension.
    #[must_use]
    pub fn largest_files(&self, under: NodeId, limit: usize, ext: Option<&str>) -> Vec<FileView> {
        if limit == 0 || self.get_live(under).is_none() {
            return Vec::new();
        }
        let wanted_ext = match ext {
            Some(e) => match self.lookup_ext_id(e) {
                Some(id) => Some(id),
                None => return Vec::new(),
            },
            None => None,
        };

        let mut heap: BinaryHeap<(Reverse<u64>, NodeId)> =
            BinaryHeap::with_capacity(limit.min(1024));
        let mut stack = vec![under];

        while let Some(id) = stack.pop() {
            let node = &self.nodes[id as usize];
            if node.is_removed() {
                continue;
            }
            if node.is_dir() {
                for cid in node.child_range() {
                    if !self.nodes[cid].is_removed() {
                        stack.push(cid as NodeId);
                    }
                }
            } else if wanted_ext.is_none_or(|e| node.ext == e) {
                let candidate = (Reverse(node.size), id);
                if heap.len() < limit {
                    heap.push(candidate);
                } else if let Some(&worst) = heap.peek()
                    && candidate < worst
                {
                    heap.pop();
                    heap.push(candidate);
                }
            }
        }

        let mut out: Vec<FileView> = heap
            .into_iter()
            .filter_map(|(_, id)| self.file_view(id))
            .collect();
        out.sort_by(|a, b| {
            b.node
                .size
                .cmp(&a.node.size)
                .then_with(|| a.path.cmp(&b.path))
        });
        out
    }

    /// Aggregate total bytes and file counts by extension under `under`, sorted by bytes descending.
    #[must_use]
    pub fn extensions(&self, under: NodeId) -> Vec<ExtStat> {
        if self.get_live(under).is_none() {
            return Vec::new();
        }
        let mut totals = vec![(0u64, 0u64); self.exts.len()];
        let mut stack = vec![under];

        while let Some(id) = stack.pop() {
            let node = &self.nodes[id as usize];
            if node.is_removed() {
                continue;
            }
            if node.is_dir() {
                for cid in node.child_range() {
                    if !self.nodes[cid].is_removed() {
                        stack.push(cid as NodeId);
                    }
                }
            } else if let Some(slot) = totals.get_mut(node.ext as usize) {
                slot.0 = slot.0.saturating_add(node.size);
                slot.1 += 1;
            }
        }

        let mut out: Vec<ExtStat> = totals
            .into_iter()
            .enumerate()
            .filter(|(_, (_, files))| *files > 0)
            .map(|(idx, (bytes, files))| ExtStat {
                ext: self.exts[idx].to_string(),
                bytes,
                files,
            })
            .collect();
        out.sort_by(|a, b| {
            b.bytes
                .cmp(&a.bytes)
                .then_with(|| b.files.cmp(&a.files))
                .then_with(|| a.ext.cmp(&b.ext))
        });
        out
    }

    /// Search files and directories under `under` by case-insensitive name substring, sorted by size descending.
    #[must_use]
    pub fn search(&self, under: NodeId, query: &str, limit: usize) -> Vec<FileView> {
        let Some(root_node) = self.get_live(under) else {
            return Vec::new();
        };
        if limit == 0 {
            return Vec::new();
        }

        let ascii_needle = query.is_ascii().then(|| query.to_ascii_lowercase());
        let unicode_needle = (!query.is_ascii()).then(|| query.to_lowercase());

        let mut stack = Vec::new();
        if root_node.is_dir() {
            for cid in root_node.child_range() {
                if !self.nodes[cid].is_removed() {
                    stack.push(cid as NodeId);
                }
            }
        } else {
            stack.push(under);
        }

        let mut heap: BinaryHeap<(Reverse<u64>, NodeId)> =
            BinaryHeap::with_capacity(limit.min(1024));

        while let Some(id) = stack.pop() {
            let node = &self.nodes[id as usize];
            if node.is_removed() {
                continue;
            }
            let matched = if let Some(ref needle) = ascii_needle {
                contains_ascii_icase(&node.name, needle.as_bytes())
            } else if let Some(ref needle) = unicode_needle {
                node.name.to_lowercase().contains(needle)
            } else {
                false
            };

            if matched {
                let candidate = (Reverse(node.size), id);
                if heap.len() < limit {
                    heap.push(candidate);
                } else if let Some(&worst) = heap.peek()
                    && candidate < worst
                {
                    heap.pop();
                    heap.push(candidate);
                }
            }

            if node.is_dir() {
                for cid in node.child_range() {
                    if !self.nodes[cid].is_removed() {
                        stack.push(cid as NodeId);
                    }
                }
            }
        }

        let mut out: Vec<FileView> = heap
            .into_iter()
            .filter_map(|(_, id)| self.file_view(id))
            .collect();
        out.sort_by(|a, b| {
            b.node
                .size
                .cmp(&a.node.size)
                .then_with(|| a.path.cmp(&b.path))
        });
        out
    }

    /// Mark `id` and its subtree removed, subtracting its totals from every ancestor.
    ///
    /// Returns the removed byte count, or `0` for the root, unknown, or already-removed nodes.
    pub fn remove(&mut self, id: NodeId) -> u64 {
        if id == 0 {
            return 0;
        }
        let Some(target) = self.nodes.get(id as usize) else {
            return 0;
        };
        if target.is_removed() {
            return 0;
        }

        let delta_size = target.size;
        let delta_files = target.files;
        let delta_dirs = target.dirs.saturating_add(u32::from(target.is_dir()));
        let mut parent = target.parent;

        let mut stack = vec![id];
        while let Some(cur) = stack.pop() {
            let node = &mut self.nodes[cur as usize];
            if node.is_removed() {
                continue;
            }
            node.mark_removed();
            if node.is_dir() && node.child_len > 0 {
                for cid in node.child_range() {
                    stack.push(cid as NodeId);
                }
            }
        }

        while parent != NO_PARENT {
            let Some(anc) = self.nodes.get_mut(parent as usize) else {
                break;
            };
            anc.size = anc.size.saturating_sub(delta_size);
            anc.files = anc.files.saturating_sub(delta_files);
            anc.dirs = anc.dirs.saturating_sub(delta_dirs);
            parent = anc.parent;
        }

        delta_size
    }
}

fn hash_prefix(path: &Path, cancel: &AtomicBool) -> Result<Option<blake3::Hash>, ()> {
    if cancel.load(Ordering::Relaxed) {
        return Err(());
    }
    let Ok(mut file) = fs::File::open(path) else {
        return Ok(None);
    };
    let mut buf = [0u8; PARTIAL_HASH_BYTES];
    let mut filled = 0usize;
    while filled < buf.len() {
        if cancel.load(Ordering::Relaxed) {
            return Err(());
        }
        match file.read(&mut buf[filled..]) {
            Ok(0) => break,
            Ok(n) => filled += n,
            Err(e) if e.kind() == std::io::ErrorKind::Interrupted => continue,
            Err(_) => return Ok(None),
        }
    }
    Ok(Some(blake3::hash(&buf[..filled])))
}

fn hash_full(
    path: &Path,
    cancel: &AtomicBool,
    already_credited: u64,
    reporter: &DupReporter<'_, impl Fn(&DupProgress) + Sync>,
) -> Result<Option<blake3::Hash>, ()> {
    if cancel.load(Ordering::Relaxed) {
        return Err(());
    }
    let Ok(mut file) = fs::File::open(path) else {
        return Ok(None);
    };
    let mut hasher = blake3::Hasher::new();
    let mut buf = [0u8; HASH_BUF_BYTES];
    let mut offset = 0u64;
    loop {
        if cancel.load(Ordering::Relaxed) {
            return Err(());
        }
        match file.read(&mut buf) {
            Ok(0) => break,
            Ok(n) => {
                hasher.update(&buf[..n]);
                let prev = offset;
                offset = offset.saturating_add(n as u64);
                let delta = offset
                    .saturating_sub(already_credited)
                    .saturating_sub(prev.saturating_sub(already_credited));
                reporter.add_bytes(delta);
            }
            Err(e) if e.kind() == std::io::ErrorKind::Interrupted => continue,
            Err(_) => return Ok(None),
        }
    }
    Ok(Some(hasher.finalize()))
}

/// Find duplicate files under `under` with size at least `min_size` (clamped to 1).
///
/// Candidates are grouped by size, filtered by BLAKE3 of their first 64 KiB, then verified with a
/// full BLAKE3 digest in parallel. Unreadable files are skipped.
///
/// # Errors
///
/// Returns `Err("scan cancelled")` if `cancel` becomes `true`.
pub fn duplicates(
    tree: &Tree,
    under: NodeId,
    min_size: u64,
    cancel: &AtomicBool,
    on_progress: impl Fn(&DupProgress) + Sync,
) -> Result<Vec<DupGroup>, String> {
    if cancel.load(Ordering::Relaxed) {
        return Err(CANCELLED_ERR.into());
    }
    if tree.get_live(under).is_none() {
        return Ok(Vec::new());
    }

    let floor = min_size.max(1);
    let mut by_size: HashMap<u64, Vec<NodeId>> = HashMap::new();
    let mut stack = vec![under];

    while let Some(id) = stack.pop() {
        let node = &tree.nodes[id as usize];
        if node.is_removed() {
            continue;
        }
        if node.is_dir() {
            for cid in node.child_range() {
                if !tree.nodes[cid].is_removed() {
                    stack.push(cid as NodeId);
                }
            }
        } else if node.size >= floor {
            by_size.entry(node.size).or_default().push(id);
        }
    }

    let mut small_candidates: Vec<(u64, NodeId, PathBuf)> = Vec::new();
    let mut large_candidates: Vec<(u64, NodeId, PathBuf)> = Vec::new();
    let mut total_bytes = 0u64;

    for (size, ids) in by_size {
        if ids.len() < 2 {
            continue;
        }
        for id in ids {
            let Some(path) = tree.path(id) else {
                continue;
            };
            total_bytes = total_bytes.saturating_add(size);
            if size <= PARTIAL_HASH_BYTES as u64 {
                small_candidates.push((size, id, path));
            } else {
                large_candidates.push((size, id, path));
            }
        }
    }

    if small_candidates.is_empty() && large_candidates.is_empty() {
        return Ok(Vec::new());
    }

    let reporter = DupReporter::new(total_bytes, &on_progress);

    // Stage 2: partial 64 KiB BLAKE3 for files larger than 64 KiB.
    let partial_results: Vec<Option<(u64, blake3::Hash, NodeId, PathBuf)>> = large_candidates
        .into_par_iter()
        .map(|(size, id, path)| {
            let hash_opt = hash_prefix(&path, cancel)?;
            if let Some(h) = hash_opt {
                reporter.add_bytes(PARTIAL_HASH_BYTES as u64);
                Ok(Some((size, h, id, path)))
            } else {
                reporter.add_bytes(size);
                Ok(None)
            }
        })
        .collect::<Result<Vec<_>, ()>>()
        .map_err(|()| CANCELLED_ERR.to_string())?;

    let mut by_partial: HashMap<(u64, blake3::Hash), Vec<(NodeId, PathBuf)>> = HashMap::new();
    for item in partial_results.into_iter().flatten() {
        by_partial
            .entry((item.0, item.1))
            .or_default()
            .push((item.2, item.3));
    }

    let mut full_candidates: Vec<(u64, NodeId, PathBuf, u64)> =
        Vec::with_capacity(small_candidates.len());
    for (size, id, path) in small_candidates {
        full_candidates.push((size, id, path, 0));
    }
    for ((size, _), entries) in by_partial {
        if entries.len() < 2 {
            reporter.add_bytes(size.saturating_sub(PARTIAL_HASH_BYTES as u64));
            continue;
        }
        for (id, path) in entries {
            full_candidates.push((size, id, path, PARTIAL_HASH_BYTES as u64));
        }
    }

    // Stage 3: full BLAKE3 verification in parallel.
    let full_groups: Mutex<HashMap<(u64, blake3::Hash), Vec<NodeId>>> = Mutex::new(HashMap::new());
    full_candidates
        .into_par_iter()
        .try_for_each(|(size, id, path, credited)| -> Result<(), ()> {
            let hash_opt = hash_full(&path, cancel, credited, &reporter)?;
            let Some(hash) = hash_opt else {
                reporter.add_bytes(size.saturating_sub(credited));
                return Ok(());
            };
            let mut map = full_groups.lock().unwrap_or_else(|e| e.into_inner());
            let bucket = map.entry((size, hash)).or_default();
            bucket.push(id);
            if bucket.len() == 2 {
                reporter.inc_groups();
            }
            Ok(())
        })
        .map_err(|()| CANCELLED_ERR.to_string())?;

    let groups_map = full_groups.into_inner().unwrap_or_else(|e| e.into_inner());
    let mut out = Vec::new();
    for ((size, hash), ids) in groups_map {
        if ids.len() < 2 {
            continue;
        }
        let mut files: Vec<FileView> = ids
            .into_iter()
            .filter_map(|id| tree.file_view(id))
            .collect();
        if files.len() < 2 {
            continue;
        }
        files.sort_by(|a, b| a.path.cmp(&b.path));
        out.push(DupGroup {
            size,
            hash: hash.to_hex().to_string(),
            files,
        });
    }

    out.sort_by(|a, b| {
        let waste_a = a
            .size
            .saturating_mul((a.files.len() as u64).saturating_sub(1));
        let waste_b = b
            .size
            .saturating_mul((b.files.len() as u64).saturating_sub(1));
        waste_b
            .cmp(&waste_a)
            .then_with(|| b.size.cmp(&a.size))
            .then_with(|| a.hash.cmp(&b.hash))
    });

    Ok(out)
}

/// Validate that a user-picked path is safe to delete.
///
/// On Windows, canonicalizes the path and enforces [`util::ProtectedWin`] rules with a minimum of
/// 2 path components (refusing drive roots, protected system/profile paths, and registered WSL
/// disks, while allowing top-level user folders like `D:\Games`). On non-Windows platforms,
/// refuses `/` and paths with fewer than 2 normal components.
///
/// # Errors
///
/// Returns a descriptive error string when the path is protected, non-absolute, missing (Windows),
/// or too shallow to delete safely.
pub fn check_deletable(path: &Path, prot: &util::ProtectedWin) -> Result<(), String> {
    #[cfg(windows)]
    {
        let raw = path.to_string_lossy();
        let canon = util::canon_win(&raw)
            .ok_or_else(|| format!("does not exist or cannot access: {}", path.display()))?;
        // UNC: \\server\share counts as 2 components; a share root is as dangerous as a drive root.
        let min_comps = if canon.starts_with(r"\\") { 3 } else { 2 };
        util::check_win_depth(&canon, prot, min_comps)
    }

    #[cfg(not(windows))]
    {
        let _ = prot;
        let resolved = fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf());
        if !resolved.is_absolute() {
            return Err(format!("refusing non-absolute path: {}", path.display()));
        }
        let normal_count = resolved
            .components()
            .filter(|c| matches!(c, std::path::Component::Normal(_)))
            .count();
        if normal_count < 2 {
            return Err(format!(
                "refusing root or top-level path (< 2 components): {}",
                path.display()
            ));
        }
        Ok(())
    }
}

/// Delete a file or directory after verifying [`check_deletable`], returning freed bytes.
///
/// When `permanent` is `false`, moves the target to the OS Recycle Bin via `trash::delete`.
/// When `permanent` is `true`, deletes directly via [`util::delete_entry`] without following
/// symlinks or junctions.
///
/// # Errors
///
/// Returns an error if [`check_deletable`] rejects the path, metadata cannot be read, or deletion
/// fails.
pub fn delete_path(path: &Path, permanent: bool, prot: &util::ProtectedWin) -> Result<u64, String> {
    check_deletable(path, prot)?;

    let meta =
        fs::symlink_metadata(path).map_err(|e| format!("cannot stat {}: {e}", path.display()))?;
    let bytes = if util::is_reparse_or_symlink(&meta) {
        0
    } else if meta.is_dir() {
        util::dir_size(path)
    } else {
        meta.len()
    };

    if permanent {
        let mut stats = util::CleanStats::default();
        if !util::delete_entry(path, &mut stats) {
            return Err(format!(
                "could not delete {}: {} item(s) in use or access denied; the rest was deleted, scan again to refresh",
                path.display(),
                stats.skipped.max(1)
            ));
        }
    } else {
        trash::delete(path)
            .map_err(|e| format!("failed to move {} to trash: {e}", path.display()))?;
    }

    Ok(bytes)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::AtomicUsize;

    struct TempDirGuard {
        path: PathBuf,
    }

    impl TempDirGuard {
        fn new(tag: &str) -> Self {
            static COUNTER: AtomicUsize = AtomicUsize::new(0);
            let seq = COUNTER.fetch_add(1, Ordering::Relaxed);
            let pid = std::process::id();
            let nanos = SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .map_or(0, |d| d.as_nanos());
            let path =
                std::env::temp_dir().join(format!("cleanup_analyze_{tag}_{pid}_{seq}_{nanos}"));
            fs::create_dir_all(&path).expect("create temp fixture dir");
            Self { path }
        }

        fn path(&self) -> &Path {
            &self.path
        }
    }

    impl Drop for TempDirGuard {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.path);
        }
    }

    fn write_bytes(path: &Path, data: &[u8]) {
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent).expect("create parent dirs");
        }
        fs::write(path, data).expect("write fixture file");
    }

    fn empty_prot() -> util::ProtectedWin {
        util::ProtectedWin {
            ancestors_forbidden: Vec::new(),
            inside_forbidden: Vec::new(),
            reg_vhdxs: Vec::new(),
        }
    }

    /// Build a deterministic fixture tree:
    /// - root/
    ///   - alpha/
    ///     - dup_a.txt      (100 bytes, 'A')
    ///     - diff_same.txt  (100 bytes, 'B')
    ///     - nested/
    ///       - big.LOG      (500 bytes, 'C')
    ///       - README       (50 bytes, no extension)
    ///   - beta/
    ///     - dup_b.txt      (100 bytes, 'A' — identical to dup_a.txt)
    ///     - large_dup1.bin (70_000 bytes, prefix 'X' + tail '1')
    ///     - large_dup2.bin (70_000 bytes, prefix 'X' + tail '1')
    ///     - large_diff.bin (70_000 bytes, prefix 'X' + tail '2')
    ///   - empty_dir/       (0 files, 0 dirs)
    ///   - [unix] dir_link -> alpha/nested (0-byte leaf file, must NOT be followed)
    ///
    /// Expected totals:
    /// - Regular files: 8 (sizes: 100 + 100 + 500 + 50 + 100 + 70_000 + 70_000 + 70_000 = 210_850)
    /// - On unix: +1 symlink leaf (0 bytes) => 9 files, total size still 210_850
    /// - Subdirs under root: alpha, alpha/nested, beta, empty_dir => 4 dirs
    fn build_fixture(tag: &str) -> TempDirGuard {
        let dir = TempDirGuard::new(tag);
        let root = dir.path();

        write_bytes(&root.join("alpha/dup_a.txt"), &[b'A'; 100]);
        write_bytes(&root.join("alpha/diff_same.txt"), &[b'B'; 100]);
        write_bytes(&root.join("alpha/nested/big.LOG"), &[b'C'; 500]);
        write_bytes(&root.join("alpha/nested/README"), &[b'R'; 50]);

        write_bytes(&root.join("beta/dup_b.txt"), &[b'A'; 100]);
        let mut big_same = vec![b'X'; 70_000];
        big_same[69_999] = b'1';
        let mut big_diff = vec![b'X'; 70_000];
        big_diff[69_999] = b'2';
        write_bytes(&root.join("beta/large_dup1.bin"), &big_same);
        write_bytes(&root.join("beta/large_dup2.bin"), &big_same);
        write_bytes(&root.join("beta/large_diff.bin"), &big_diff);

        fs::create_dir_all(root.join("empty_dir")).expect("create empty_dir");

        #[cfg(unix)]
        {
            use std::os::unix::fs::symlink;
            symlink(root.join("alpha/nested"), root.join("dir_link")).expect("create dir symlink");
        }

        dir
    }

    #[test]
    fn test_scan_queries_and_remove() {
        let fixture = build_fixture("full");
        let cancel = AtomicBool::new(false);
        let mut tree = scan(fixture.path(), &cancel, |_| {}).expect("scan fixture");

        let root_id = tree.root();
        assert_eq!(root_id, 0);
        assert_eq!(tree.root_path(), fixture.path());

        let expected_files = if cfg!(unix) { 9 } else { 8 };
        let root_view = tree.view(root_id).expect("root view");
        assert_eq!(root_view.name, fixture.path().to_string_lossy());
        assert!(root_view.is_dir);
        assert_eq!(root_view.size, 210_850);
        assert_eq!(root_view.files, expected_files);
        assert_eq!(root_view.dirs, 4);
        assert!(root_view.has_children);
        assert_eq!(root_view.ext, "");

        // Children ordered by size desc, ties by name.
        let top = tree.children(root_id);
        let top_names: Vec<&str> = top.iter().map(|n| n.name.as_str()).collect();
        if cfg!(unix) {
            assert_eq!(top_names, vec!["beta", "alpha", "dir_link", "empty_dir"]);
        } else {
            assert_eq!(top_names, vec!["beta", "alpha", "empty_dir"]);
        }
        assert_eq!(top[0].size, 210_100);
        assert_eq!(top[1].size, 750);

        // Symlink on unix must be recorded as a 0-byte leaf file and not followed.
        #[cfg(unix)]
        {
            let link_node = top.iter().find(|n| n.name == "dir_link").expect("dir_link");
            assert!(!link_node.is_dir);
            assert_eq!(link_node.size, 0);
            assert_eq!(link_node.files, 1);
            assert_eq!(link_node.dirs, 0);
            assert!(!link_node.has_children);
        }

        // Empty dir check.
        let empty_node = top
            .iter()
            .find(|n| n.name == "empty_dir")
            .expect("empty_dir");
        assert!(empty_node.is_dir);
        assert_eq!(empty_node.size, 0);
        assert_eq!(empty_node.files, 0);
        assert_eq!(empty_node.dirs, 0);
        assert!(!empty_node.has_children);

        // Ancestors chain: root -> alpha -> nested -> big.LOG.
        let alpha_id = top.iter().find(|n| n.name == "alpha").expect("alpha").id;
        let nested_id = tree
            .children(alpha_id)
            .into_iter()
            .find(|n| n.name == "nested")
            .expect("nested")
            .id;
        let big_log_id = tree
            .children(nested_id)
            .into_iter()
            .find(|n| n.name == "big.LOG")
            .expect("big.LOG")
            .id;

        let chain = tree.ancestors(big_log_id);
        let chain_ids: Vec<NodeId> = chain.iter().map(|n| n.id).collect();
        assert_eq!(chain_ids, vec![root_id, alpha_id, nested_id, big_log_id]);
        assert_eq!(
            tree.path(big_log_id).expect("big.LOG path"),
            fixture.path().join("alpha/nested/big.LOG")
        );

        // largest_files ordering + extension filters (case-insensitive & "" for no ext).
        let largest_all = tree.largest_files(root_id, 4, None);
        assert_eq!(largest_all.len(), 4);
        assert_eq!(largest_all[0].node.size, 70_000);
        assert_eq!(largest_all[1].node.size, 70_000);
        assert_eq!(largest_all[2].node.size, 70_000);
        assert_eq!(largest_all[3].node.name, "big.LOG");
        assert_eq!(largest_all[3].node.size, 500);

        let logs = tree.largest_files(root_id, 10, Some("LOG"));
        assert_eq!(logs.len(), 1);
        assert_eq!(logs[0].node.name, "big.LOG");
        assert_eq!(logs[0].node.ext, "log");

        let txts = tree.largest_files(root_id, 10, Some("TXT"));
        assert_eq!(txts.len(), 3);
        assert!(
            txts.iter()
                .all(|f| f.node.size == 100 && f.node.ext == "txt")
        );

        let no_ext = tree.largest_files(root_id, 10, Some(""));
        let expected_no_ext = if cfg!(unix) { 2 } else { 1 };
        assert_eq!(no_ext.len(), expected_no_ext);
        assert_eq!(no_ext[0].node.name, "README");
        assert_eq!(no_ext[0].node.size, 50);

        // extensions totals sorted by bytes desc.
        let exts = tree.extensions(root_id);
        assert_eq!(
            exts,
            vec![
                ExtStat {
                    ext: "bin".into(),
                    bytes: 210_000,
                    files: 3,
                },
                ExtStat {
                    ext: "log".into(),
                    bytes: 500,
                    files: 1,
                },
                ExtStat {
                    ext: "txt".into(),
                    bytes: 300,
                    files: 3,
                },
                ExtStat {
                    ext: "".into(),
                    bytes: 50,
                    files: if cfg!(unix) { 2 } else { 1 },
                },
            ]
        );

        // search case-insensitivity across files and dirs.
        let hits = tree.search(root_id, "BIG", 10);
        assert_eq!(hits.len(), 1);
        assert_eq!(hits[0].node.name, "big.LOG");
        let dir_hits = tree.search(root_id, "ALP", 10);
        assert_eq!(dir_hits.len(), 1);
        assert!(dir_hits[0].node.is_dir);
        assert_eq!(dir_hits[0].node.name, "alpha");

        // treemap min_bytes pruning and depth 0.
        let tm_depth0 = tree.treemap(root_id, 0, 0).expect("depth0 treemap");
        assert!(tm_depth0.children.is_empty());
        assert_eq!(tm_depth0.size, 210_850);

        let tm_pruned = tree.treemap(root_id, 2, 1_000).expect("pruned treemap");
        assert_eq!(tm_pruned.children.len(), 1);
        assert_eq!(tm_pruned.children[0].name, "beta");
        assert_eq!(tm_pruned.children[0].children.len(), 3);
        assert!(
            tm_pruned.children[0]
                .children
                .iter()
                .all(|c| c.size == 70_000)
        );

        // duplicates finds both the 70_000-byte pair and the 100-byte pair, excluding same-size different files.
        let dups = duplicates(&tree, root_id, 1, &cancel, |_| {}).expect("duplicates");
        assert_eq!(dups.len(), 2);

        assert_eq!(dups[0].size, 70_000);
        assert_eq!(dups[0].files.len(), 2);
        let big_dup_names: Vec<&str> = dups[0].files.iter().map(|f| f.node.name.as_str()).collect();
        assert_eq!(big_dup_names, vec!["large_dup1.bin", "large_dup2.bin"]);

        assert_eq!(dups[1].size, 100);
        assert_eq!(dups[1].files.len(), 2);
        let small_dup_names: Vec<&str> =
            dups[1].files.iter().map(|f| f.node.name.as_str()).collect();
        assert_eq!(small_dup_names, vec!["dup_a.txt", "dup_b.txt"]);
        assert!(dups[1].files[0].path < dups[1].files[1].path);

        // remove() cannot remove root.
        assert_eq!(tree.remove(root_id), 0);

        // remove(nested_id) subtracts 550 bytes, 2 files, 1 dir from alpha and root and hides subtree.
        assert_eq!(tree.remove(nested_id), 550);
        assert_eq!(tree.remove(nested_id), 0);
        assert!(tree.view(nested_id).is_none());
        assert!(tree.view(big_log_id).is_none());
        assert!(tree.path(big_log_id).is_none());
        assert_eq!(tree.remove(big_log_id), 0);

        let alpha_after = tree.view(alpha_id).expect("alpha after remove");
        assert_eq!(alpha_after.size, 200);
        assert_eq!(alpha_after.files, 2);
        assert_eq!(alpha_after.dirs, 0);

        let root_after = tree.view(root_id).expect("root after remove");
        assert_eq!(root_after.size, 210_300);
        assert_eq!(root_after.files, expected_files - 2);
        assert_eq!(root_after.dirs, 3);
        assert!(tree.children(alpha_id).iter().all(|c| c.id != nested_id));
    }

    #[test]
    fn test_scan_and_duplicates_cancel_and_missing_root() {
        let fixture = build_fixture("cancel");

        let cancelled = AtomicBool::new(true);
        let err = scan(fixture.path(), &cancelled, |_| {}).unwrap_err();
        assert_eq!(err, "scan cancelled");

        let not_cancelled = AtomicBool::new(false);
        let missing = fixture.path().join("does_not_exist");
        assert!(scan(&missing, &not_cancelled, |_| {}).is_err());

        let tree = scan(fixture.path(), &not_cancelled, |_| {}).expect("scan ok");
        let dup_err = duplicates(&tree, tree.root(), 1, &cancelled, |_| {}).unwrap_err();
        assert_eq!(dup_err, "scan cancelled");
    }

    #[test]
    fn test_check_deletable_and_delete_path() {
        let fixture = build_fixture("delete");
        let prot = empty_prot();

        #[cfg(not(windows))]
        {
            assert!(check_deletable(Path::new("/"), &prot).is_err());
            assert!(check_deletable(Path::new("/tmp"), &prot).is_err());
            assert!(check_deletable(fixture.path(), &prot).is_ok());
        }

        let target = fixture.path().join("alpha/diff_same.txt");
        assert!(target.exists());
        let freed = delete_path(&target, true, &prot).expect("permanent delete fixture file");
        assert_eq!(freed, 100);
        assert!(!target.exists());

        #[cfg(not(windows))]
        assert!(delete_path(Path::new("/"), true, &prot).is_err());
    }

    #[test]
    fn test_check_win_depth_allows_top_level_and_blocks_protected() {
        let prot = util::ProtectedWin {
            ancestors_forbidden: vec![
                r"C:\Users\me".into(),
                r"C:\Users\me\AppData\Local".into(),
                r"C:\ProgramData".into(),
                r"C:\Users".into(),
            ],
            inside_forbidden: vec![r"C:\Windows".into(), r"C:\Program Files".into()],
            reg_vhdxs: vec![r"C:\Users\me\AppData\Local\wsl\ext4.vhdx".into()],
        };

        assert!(util::check_win_depth(r"D:\Games", &prot, 2).is_ok());
        assert!(util::check_win_depth(r"C:\", &prot, 2).is_err());
        assert!(util::check_win_depth(r"C:\Users", &prot, 2).is_err());
        assert!(util::check_win_depth(r"C:\Users\me", &prot, 2).is_err());
        assert!(util::check_win_depth(r"C:\Windows", &prot, 2).is_err());
        assert!(util::check_win_depth(r"C:\Program Files\App", &prot, 2).is_err());
        assert!(
            util::check_win_depth(r"C:\Users\me\AppData\Local\wsl\ext4.vhdx", &prot, 2).is_err()
        );
        // Original check_win still requires 3 components.
        assert!(util::check_win(r"D:\Games", &prot).is_err());
    }

    #[test]
    fn test_serde_camel_case_contract() {
        let view = NodeView {
            id: 1,
            name: "a.txt".into(),
            is_dir: false,
            size: 42,
            files: 1,
            dirs: 0,
            modified: 1_700_000_000_000,
            has_children: false,
            ext: "txt".into(),
        };
        let fv = FileView {
            node: view,
            path: "/tmp/a.txt".into(),
        };
        let json = serde_json::to_string(&fv).expect("serialize FileView");
        assert!(json.contains("\"isDir\":false"));
        assert!(json.contains("\"hasChildren\":false"));
        assert!(json.contains("\"path\":\"/tmp/a.txt\""));

        let dp = DupProgress {
            done_bytes: 10,
            total_bytes: 20,
            groups: 1,
        };
        let dp_json = serde_json::to_string(&dp).expect("serialize DupProgress");
        assert!(dp_json.contains("\"doneBytes\":10"));
        assert!(dp_json.contains("\"totalBytes\":20"));
    }
}
