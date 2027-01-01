//! WizTree-style in-memory disk analyzer, query engine, and guarded deleter.

use crate::query::{Candidate, Query};
use crate::util;
use rayon::prelude::*;
use serde::Serialize;
use std::cmp::Reverse;
use std::collections::{BinaryHeap, HashMap, VecDeque};
use std::fs::{self, Metadata};
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::time::{Instant, SystemTime, UNIX_EPOCH};

/// Identifier of a node inside a scanned [`Tree`].
pub type NodeId = u32;

const NO_PARENT: NodeId = u32::MAX;
const FLAG_DIR: u8 = 1 << 0;
const FLAG_REMOVED: u8 = 1 << 1;
const FLAG_CLOUD: u8 = 1 << 2;
const DEFAULT_CLUSTER_SIZE: u64 = 4096;
pub(crate) const PROGRESS_INTERVAL_MS: u64 = 100;
const CANCEL_CHECK_STRIDE: usize = 256;
const PROGRESS_FLUSH_STRIDE: usize = 4096;
const CANCELLED_ERR: &str = "scan cancelled";
const WALK_WEIGHT: u64 = 1 << 62;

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
    /// Estimated completion percentage from 0 to 99.
    pub percent: u8,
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
    /// Bytes allocated on disk; directories hold the sum of all descendants.
    pub allocated: u64,
    /// Whether this item, an ancestor, or a descendant is cloud-synced.
    pub cloud: bool,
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
    /// Allocated bytes on disk.
    pub size: u64,
    /// Whether this node is a directory.
    pub is_dir: bool,
    /// Lowercase file extension without dot.
    pub ext: String,
    /// Qualifying child nodes sorted by allocated bytes descending.
    pub children: Vec<TreemapNode>,
}

/// Aggregated byte total and file count for one file extension.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ExtStat {
    /// Lowercase extension without dot (`""` for files without an extension).
    pub ext: String,
    /// Total allocated bytes on disk across matching files.
    pub bytes: u64,
    /// Number of matching files.
    pub files: u64,
}

#[derive(Debug)]
struct Node {
    name: Box<str>,
    size: u64,
    allocated: u64,
    modified: i64,
    files: u32,
    dirs: u32,
    parent: NodeId,
    first_child: u32,
    child_len: u32,
    ext: u32,
    flags: u8,
}

const _: () = assert!(std::mem::size_of::<Node>() <= 72);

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
    fn is_cloud(&self) -> bool {
        (self.flags & FLAG_CLOUD) != 0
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
    canon_root: PathBuf,
    nodes: Vec<Node>,
    exts: Vec<Box<str>>,
    used_mft: bool,
}

pub(crate) struct NodeSpec {
    pub(crate) name: Box<str>,
    pub(crate) size: u64,
    pub(crate) allocated: u64,
    pub(crate) modified: i64,
    pub(crate) is_dir: bool,
    pub(crate) cloud: bool,
}

struct RawNode {
    name: Box<str>,
    size: u64,
    allocated: u64,
    modified: i64,
    is_dir: bool,
    cloud: bool,
    children: Box<[RawNode]>,
}

struct ScanReporter<'a, F> {
    files: AtomicU64,
    dirs: AtomicU64,
    bytes: AtomicU64,
    done: AtomicU64,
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
            done: AtomicU64::new(0),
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
            // Read done inside emit_lock so emitted percents never go backwards across threads.
            let done = self.done.load(Ordering::Relaxed);
            let percent = (done / (WALK_WEIGHT / 100)).min(99) as u8;
            let snap = ScanProgress {
                files: total_files,
                dirs: total_dirs,
                bytes: total_bytes,
                current: current.to_string_lossy().into_owned(),
                percent,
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

fn round_up_cluster(len: u64, cluster: u64) -> u64 {
    if len == 0 {
        return 0;
    }
    let c = cluster.max(1);
    len.div_ceil(c).saturating_mul(c)
}

#[cfg(windows)]
pub(crate) fn to_win_wide(path: &Path) -> Vec<u16> {
    use std::os::windows::ffi::OsStrExt;

    const BACKSLASH: u16 = b'\\' as u16;
    const SLASH: u16 = b'/' as u16;
    const COLON: u16 = b':' as u16;
    const QUESTION: u16 = b'?' as u16;
    const DOT: u16 = b'.' as u16;

    let raw: Vec<u16> = path.as_os_str().encode_wide().collect();
    let has_device_prefix = raw.len() >= 4
        && raw[0] == BACKSLASH
        && raw[1] == BACKSLASH
        && (raw[2] == QUESTION || raw[2] == DOT)
        && raw[3] == BACKSLASH;

    if raw.len() >= 259 && !has_device_prefix {
        let is_unc = raw.len() >= 2 && raw[0] == BACKSLASH && raw[1] == BACKSLASH;
        let is_drive_abs = raw.len() >= 3
            && u8::try_from(raw[0]).is_ok_and(|b| b.is_ascii_alphabetic())
            && raw[1] == COLON
            && (raw[2] == BACKSLASH || raw[2] == SLASH);

        if is_unc {
            let prefix: [u16; 8] = [
                BACKSLASH,
                BACKSLASH,
                QUESTION,
                BACKSLASH,
                b'U' as u16,
                b'N' as u16,
                b'C' as u16,
                BACKSLASH,
            ];
            let mut out = Vec::with_capacity(prefix.len() + raw.len() - 1);
            out.extend_from_slice(&prefix);
            out.extend(
                raw[2..]
                    .iter()
                    .map(|&u| if u == SLASH { BACKSLASH } else { u }),
            );
            out.push(0);
            return out;
        }
        if is_drive_abs {
            let prefix: [u16; 4] = [BACKSLASH, BACKSLASH, QUESTION, BACKSLASH];
            let mut out = Vec::with_capacity(prefix.len() + raw.len() + 1);
            out.extend_from_slice(&prefix);
            out.extend(raw.iter().map(|&u| if u == SLASH { BACKSLASH } else { u }));
            out.push(0);
            return out;
        }
    }

    let mut out = raw;
    out.push(0);
    out
}

#[cfg(windows)]
fn volume_cluster_size(root: &Path) -> u64 {
    use windows_sys::Win32::Storage::FileSystem::{GetDiskFreeSpaceW, GetVolumePathNameW};

    let wide = to_win_wide(root);
    let mut vol_buf = vec![0u16; wide.len().max(260) + 1];
    let buf_len = u32::try_from(vol_buf.len()).unwrap_or(u32::MAX);
    // SAFETY: `wide` is NUL-terminated and `vol_buf` has `buf_len` writable UTF-16 units.
    if unsafe { GetVolumePathNameW(wide.as_ptr(), vol_buf.as_mut_ptr(), buf_len) } == 0 {
        return DEFAULT_CLUSTER_SIZE;
    }

    let mut sectors_per_cluster = 0u32;
    let mut bytes_per_sector = 0u32;
    let mut free_clusters = 0u32;
    let mut total_clusters = 0u32;
    // SAFETY: `vol_buf` is NUL-terminated by `GetVolumePathNameW` and output pointers are valid.
    let ok = unsafe {
        GetDiskFreeSpaceW(
            vol_buf.as_ptr(),
            &mut sectors_per_cluster,
            &mut bytes_per_sector,
            &mut free_clusters,
            &mut total_clusters,
        )
    };
    if ok != 0 {
        let cluster = u64::from(sectors_per_cluster).saturating_mul(u64::from(bytes_per_sector));
        if cluster > 0 {
            return cluster;
        }
    }
    DEFAULT_CLUSTER_SIZE
}

#[cfg(not(windows))]
fn volume_cluster_size(_root: &Path) -> u64 {
    DEFAULT_CLUSTER_SIZE
}

#[cfg(windows)]
fn walked_file_allocated(path: &Path, meta: &Metadata, cluster: u64) -> u64 {
    use std::os::windows::fs::MetadataExt;
    use windows_sys::Win32::Foundation::GetLastError;
    use windows_sys::Win32::Storage::FileSystem::{GetCompressedFileSizeW, INVALID_FILE_SIZE};

    const ALLOC_QUERY_ATTRS: u32 =
        // ponytail: CompactOS (WOF) files hide their compression here and count at full size; finding
        // them needs an open per file. The MFT scan gets them right.
        0x0000_0200 | 0x0000_0400 | 0x0000_0800 | 0x0000_1000 | 0x0004_0000 | 0x0040_0000;

    let len = meta.len();
    if (meta.file_attributes() & ALLOC_QUERY_ATTRS) != 0 {
        let wide = to_win_wide(path);
        let mut hi = 0u32;
        // SAFETY: `wide` is NUL-terminated and `hi` points to valid writable storage.
        let lo = unsafe { GetCompressedFileSizeW(wide.as_ptr(), &mut hi) };
        if lo != INVALID_FILE_SIZE || unsafe { GetLastError() } == 0 {
            return (u64::from(hi) << 32) | u64::from(lo);
        }
    }
    round_up_cluster(len, cluster)
}

#[cfg(not(windows))]
fn walked_file_allocated(_path: &Path, meta: &Metadata, cluster: u64) -> u64 {
    round_up_cluster(meta.len(), cluster)
}

#[cfg(windows)]
fn query_reparse_tag(path: &Path) -> Option<u32> {
    use std::mem::MaybeUninit;
    use windows_sys::Win32::Foundation::INVALID_HANDLE_VALUE;
    use windows_sys::Win32::Storage::FileSystem::{FindClose, FindFirstFileW, WIN32_FIND_DATAW};

    let mut wide = to_win_wide(path);
    wide.pop();
    while wide
        .last()
        .is_some_and(|&u| u == b'\\' as u16 || u == b'/' as u16)
    {
        wide.pop();
    }
    if wide.is_empty() || wide.last() == Some(&(b':' as u16)) {
        return None;
    }
    wide.push(0);

    let mut data = MaybeUninit::<WIN32_FIND_DATAW>::zeroed();
    // SAFETY: `wide` is NUL-terminated and `data` points to valid writable `WIN32_FIND_DATAW`.
    let handle = unsafe { FindFirstFileW(wide.as_ptr(), data.as_mut_ptr()) };
    if handle == INVALID_HANDLE_VALUE {
        return None;
    }
    // SAFETY: `FindFirstFileW` succeeded, so `data` is initialized and `handle` is valid to close.
    let d = unsafe {
        let d = data.assume_init();
        FindClose(handle);
        d
    };
    ((d.dwFileAttributes & 0x0400) != 0).then_some(d.dwReserved0)
}

#[cfg(windows)]
fn is_cloud_reparse_entry(path: &Path, meta: &Metadata, parent_cloud: bool) -> bool {
    use std::os::windows::fs::MetadataExt;
    // PINNED | UNPINNED | RECALL_ON_DATA_ACCESS: set by sync engines, and visible even where
    // Windows hides a placeholder's reparse point from us.
    const CLOUD_ATTRS: u32 = 0x0008_0000 | 0x0010_0000 | 0x0040_0000;
    let attrs = meta.file_attributes();
    parent_cloud
        || (attrs & CLOUD_ATTRS) != 0
        || ((attrs & 0x0400) != 0
            && query_reparse_tag(path).is_some_and(util::is_cloud_reparse_tag))
}

/// Whether `root` or a folder above it is a cloud sync folder. Asks the parent directory's listing,
/// because metadata read by opening a OneDrive folder doesn't show its reparse point.
#[cfg(windows)]
fn is_inside_cloud(root: &Path) -> bool {
    root.ancestors()
        .any(|p| query_reparse_tag(p).is_some_and(util::is_cloud_reparse_tag))
}

#[cfg(not(windows))]
fn is_inside_cloud(_root: &Path) -> bool {
    false
}

#[cfg(not(windows))]
fn is_cloud_reparse_entry(_path: &Path, _meta: &Metadata, parent_cloud: bool) -> bool {
    parent_cloud
}

fn scan_dir(
    dir_path: &Path,
    cluster: u64,
    parent_cloud: bool,
    share: u64,
    cancel: &AtomicBool,
    prog: &ScanReporter<'_, impl Fn(&ScanProgress) + Sync>,
) -> Result<Box<[RawNode]>, ()> {
    if cancel.load(Ordering::Relaxed) {
        return Err(());
    }
    let Ok(rd) = fs::read_dir(dir_path) else {
        prog.done.fetch_add(share, Ordering::Relaxed);
        return Ok(Box::new([]));
    };

    let mut entries = Vec::new();
    let mut subdirs: Vec<(PathBuf, Box<str>, i64, bool)> = Vec::new();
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

        if util::is_link(&meta) {
            entries.push(RawNode {
                name,
                size: 0,
                allocated: 0,
                modified,
                is_dir: false,
                cloud: parent_cloud,
                children: Box::new([]),
            });
            local_files += 1;
        } else if meta.is_dir() {
            let path = entry.path();
            let cloud = is_cloud_reparse_entry(&path, &meta, parent_cloud);
            subdirs.push((path, name, modified, cloud));
            local_dirs += 1;
        } else {
            let path = entry.path();
            let size = meta.len();
            let allocated = walked_file_allocated(&path, &meta, cluster);
            let cloud = is_cloud_reparse_entry(&path, &meta, parent_cloud);
            entries.push(RawNode {
                name,
                size,
                allocated,
                modified,
                is_dir: false,
                cloud,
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

    let n = subdirs.len() as u64;
    let (own, child_share) = if n == 0 {
        (share, 0)
    } else {
        let cs = share / (n + 1);
        (share - n * cs, cs)
    };
    prog.done.fetch_add(own, Ordering::Relaxed);

    if local_files > 0 || local_dirs > 0 || local_bytes > 0 {
        prog.add(local_files, local_dirs, local_bytes, dir_path);
    }

    if subdirs.is_empty() {
        return Ok(entries.into_boxed_slice());
    }

    if subdirs.len() == 1 {
        if let Some((path, name, modified, cloud)) = subdirs.into_iter().next() {
            let children = scan_dir(&path, cluster, cloud, child_share, cancel, prog)?;
            entries.push(RawNode {
                name,
                size: 0,
                allocated: 0,
                modified,
                is_dir: true,
                cloud,
                children,
            });
        }
        return Ok(entries.into_boxed_slice());
    }

    let dir_nodes: Vec<RawNode> = subdirs
        .into_par_iter()
        .map(|(path, name, modified, cloud)| {
            let children = scan_dir(&path, cluster, cloud, child_share, cancel, prog)?;
            Ok(RawNode {
                name,
                size: 0,
                allocated: 0,
                modified,
                is_dir: true,
                cloud,
                children,
            })
        })
        .collect::<Result<Vec<_>, ()>>()?;

    entries.reserve(dir_nodes.len());
    entries.extend(dir_nodes);
    Ok(entries.into_boxed_slice())
}

/// Recompute a directory node's totals, newest mtime, and cloud flag from its live direct children.
fn aggregate_dir(nodes: &mut [Node], idx: usize) {
    if !nodes[idx].is_dir() || nodes[idx].child_len == 0 {
        return;
    }
    let range = nodes[idx].child_range();
    let mut size = 0u64;
    let mut allocated = 0u64;
    let mut files = 0u32;
    let mut dirs = 0u32;
    let mut newest = i64::MIN;
    let mut has_live = false;
    let mut has_cloud = false;

    for child in &nodes[range] {
        if child.is_removed() {
            continue;
        }
        has_live = true;
        size = size.saturating_add(child.size);
        allocated = allocated.saturating_add(child.allocated);
        files = files.saturating_add(child.files);
        dirs = dirs
            .saturating_add(child.dirs)
            .saturating_add(u32::from(child.is_dir()));
        if child.modified > newest {
            newest = child.modified;
        }
        if child.is_cloud() {
            has_cloud = true;
        }
    }

    let dir = &mut nodes[idx];
    dir.size = size;
    dir.allocated = allocated;
    dir.files = files;
    dir.dirs = dirs;
    if has_live {
        dir.modified = newest;
    }
    if has_cloud {
        dir.flags |= FLAG_CLOUD;
    }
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
    let mut root_flags = 0u8;
    if root.is_dir {
        root_flags |= FLAG_DIR;
    }
    if root.cloud {
        root_flags |= FLAG_CLOUD;
    }
    nodes.push(Node {
        name: root.name,
        size: root.size,
        allocated: root.allocated,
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
        let parent_cloud = parent_node.is_cloud();

        nodes.reserve(child_buf.len());
        for (spec, child_key) in child_buf.drain(..) {
            let id = u32::try_from(nodes.len())
                .map_err(|_| "tree exceeds u32 node limit".to_string())?;
            let ext = intern_ext(spec.is_dir, &spec.name, &mut exts, &mut ext_map);
            let mut flags = 0u8;
            if spec.is_dir {
                flags |= FLAG_DIR;
            }
            if spec.cloud || parent_cloud {
                flags |= FLAG_CLOUD;
            }
            nodes.push(Node {
                name: spec.name,
                size: spec.size,
                allocated: spec.allocated,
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
        aggregate_dir(&mut nodes, idx);
    }

    nodes.shrink_to_fit();
    exts.shrink_to_fit();

    Ok(Tree {
        canon_root: root_path.clone(),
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
        allocated: root_raw.allocated,
        modified: root_raw.modified,
        is_dir: root_raw.is_dir,
        cloud: root_raw.cloud,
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
                        allocated: raw.allocated,
                        modified: raw.modified,
                        is_dir: raw.is_dir,
                        cloud: raw.cloud,
                    },
                    raw.children,
                ));
            }
        },
    )
}

/// Walk `root` in parallel and return an aggregated [`Tree`].
///
/// Symlinks, junctions, and mount points are recorded as 0-byte leaf files and never followed.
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
    // A bare `C:` means the whole drive to the MFT scan, but the current folder to `canonicalize`.
    #[cfg(windows)]
    let drive_root = crate::mft::volume_root_drive(root).map(|d| PathBuf::from(format!(r"{d}:\")));
    #[cfg(windows)]
    let root = drive_root.as_deref().unwrap_or(root);
    let canon_root = util::canon_win(&root.to_string_lossy());
    let mut tree = scan_tree(root, cancel, on_progress)?;
    if let Some(canon) = canon_root {
        tree.canon_root = PathBuf::from(canon);
    }
    Ok(tree)
}

fn scan_tree(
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

    if util::is_link(&meta) {
        let raw = RawNode {
            name: root_name,
            size: 0,
            allocated: 0,
            modified: root_mtime,
            is_dir: false,
            cloud: false,
            children: Box::new([]),
        };
        return flatten_and_aggregate(root.to_path_buf(), raw, 1);
    }

    let cluster = volume_cluster_size(root);
    let root_cloud = is_cloud_reparse_entry(root, &meta, is_inside_cloud(root));

    if !meta.is_dir() {
        let allocated = walked_file_allocated(root, &meta, cluster);
        let raw = RawNode {
            name: root_name,
            size: meta.len(),
            allocated,
            modified: root_mtime,
            is_dir: false,
            cloud: root_cloud,
            children: Box::new([]),
        };
        return flatten_and_aggregate(root.to_path_buf(), raw, 1);
    }

    let reporter = ScanReporter::new(&on_progress);
    let children = scan_dir(root, cluster, root_cloud, WALK_WEIGHT, cancel, &reporter)
        .map_err(|()| CANCELLED_ERR.to_string())?;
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
        allocated: 0,
        modified: root_mtime,
        is_dir: true,
        cloud: root_cloud,
        children,
    };
    flatten_and_aggregate(root.to_path_buf(), root_raw, est_nodes)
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

    /// Where the root really was when it was scanned. Deletes are checked against this, so a root
    /// replaced by a junction after the scan can't redirect them.
    #[must_use]
    pub fn canon_root(&self) -> &Path {
        &self.canon_root
    }

    /// Whether this tree came from reading the NTFS MFT directly.
    #[must_use]
    pub fn used_mft(&self) -> bool {
        self.used_mft
    }

    pub(crate) fn dir_allocated(&self, id: NodeId) -> Option<(&str, u64)> {
        let node = self.get_live(id)?;
        node.is_dir()
            .then_some((node.name.as_ref(), node.allocated))
    }

    pub(crate) fn push_child_dirs(&self, id: NodeId, out: &mut Vec<NodeId>) {
        let Some(parent) = self.get_live(id) else {
            return;
        };
        if !parent.is_dir() || parent.child_len == 0 {
            return;
        }
        for cid in parent.child_range() {
            let child = &self.nodes[cid];
            if !child.is_removed() && child.is_dir() {
                out.push(cid as NodeId);
            }
        }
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
            allocated: node.allocated,
            cloud: node.is_cloud(),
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

    /// Return live direct children of `id`, sorted by allocated bytes descending, then logical size descending, then name ascending.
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
        out.sort_by(|a, b| {
            b.allocated
                .cmp(&a.allocated)
                .then_with(|| b.size.cmp(&a.size))
                .then_with(|| a.name.cmp(&b.name))
        });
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

    /// Build a recursive treemap rooted at `id`, pruning children with allocated bytes smaller than `min_bytes`.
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
                if !child.is_removed() && child.allocated >= min_bytes {
                    kids.push(self.build_treemap(cid as NodeId, depth_left - 1, min_bytes));
                }
            }
            kids.sort_by(|a, b| {
                b.size
                    .cmp(&a.size)
                    .then_with(|| {
                        self.nodes[b.id as usize]
                            .size
                            .cmp(&self.nodes[a.id as usize].size)
                    })
                    .then_with(|| a.name.cmp(&b.name))
            });
            kids
        };
        TreemapNode {
            id,
            name: node.name.to_string(),
            size: node.allocated,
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

        let mut heap: BinaryHeap<(Reverse<u64>, Reverse<u64>, NodeId)> =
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
                let candidate = (Reverse(node.allocated), Reverse(node.size), id);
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
            .filter_map(|(_, _, id)| self.file_view(id))
            .collect();
        out.sort_by(|a, b| {
            b.node
                .allocated
                .cmp(&a.node.allocated)
                .then_with(|| b.node.size.cmp(&a.node.size))
                .then_with(|| a.path.cmp(&b.path))
        });
        out
    }

    /// Aggregate total allocated bytes and file counts by extension under `under`, sorted by bytes descending.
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
                slot.0 = slot.0.saturating_add(node.allocated);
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

    /// Search files and directories under `under` with the [`Query`] syntax, sorted by allocated bytes descending.
    ///
    /// `tz_offset_min` is UTC minus local time in minutes, as JS `Date.getTimezoneOffset()` returns it.
    ///
    /// # Errors
    ///
    /// Returns a user-readable message when `query` cannot be parsed.
    // ponytail: today's UTC offset is used for every date, so days across a DST change are off by an hour.
    pub fn search(
        &self,
        under: NodeId,
        query: &str,
        limit: usize,
        tz_offset_min: i32,
    ) -> Result<Vec<FileView>, String> {
        let query = Query::parse(query, system_time_to_ms(SystemTime::now()), tz_offset_min)?;
        let Some(root_node) = self.get_live(under) else {
            return Ok(Vec::new());
        };
        if limit == 0 {
            return Ok(Vec::new());
        }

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

        let mut heap: BinaryHeap<(Reverse<u64>, Reverse<u64>, NodeId)> =
            BinaryHeap::with_capacity(limit.min(1024));

        // Siblings are popped together, so remembering one parent folder avoids most path rebuilds.
        let mut parent_path: Option<(NodeId, PathBuf)> = None;
        while let Some(id) = stack.pop() {
            let node = &self.nodes[id as usize];
            if node.is_removed() {
                continue;
            }
            let candidate = Candidate {
                name: &node.name,
                is_dir: node.is_dir(),
                size: node.size,
                allocated: node.allocated,
                modified: node.modified,
            };
            let matched = query.matches(&candidate, || {
                let full = match &parent_path {
                    Some((pid, dir)) if *pid == node.parent => dir.join(&*node.name),
                    _ => {
                        let full = self.path(id).unwrap_or_default();
                        if let Some(dir) = full.parent().filter(|_| id != 0) {
                            parent_path = Some((node.parent, dir.to_path_buf()));
                        }
                        full
                    }
                };
                full.to_string_lossy().into_owned()
            });

            if matched {
                let candidate = (Reverse(node.allocated), Reverse(node.size), id);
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
            .filter_map(|(_, _, id)| self.file_view(id))
            .collect();
        out.sort_by(|a, b| {
            b.node
                .allocated
                .cmp(&a.node.allocated)
                .then_with(|| b.node.size.cmp(&a.node.size))
                .then_with(|| a.path.cmp(&b.path))
        });
        Ok(out)
    }

    /// Mark `id` and its subtree removed, subtracting its totals from every ancestor.
    ///
    /// Returns the removed allocated byte count, or `0` for the root, unknown, or already-removed nodes.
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
        let delta_allocated = target.allocated;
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
            anc.allocated = anc.allocated.saturating_sub(delta_allocated);
            anc.files = anc.files.saturating_sub(delta_files);
            anc.dirs = anc.dirs.saturating_sub(delta_dirs);
            parent = anc.parent;
        }

        delta_allocated
    }

    /// Replace node `id` in place with a freshly scanned subtree `sub` and re-aggregate ancestors.
    ///
    /// Node `id` keeps its arena slot, name, and parent so the parent's `child_range` stays valid.
    /// Returns `false` without mutating when `id` is `0`, unknown, removed, `sub` is empty, or new
    /// node IDs would overflow `u32`.
    pub fn graft(&mut self, id: NodeId, sub: Tree) -> bool {
        if id == 0 || sub.nodes.is_empty() {
            return false;
        }
        let Some(target) = self.get_live(id) else {
            return false;
        };
        let extra = sub.nodes.len() - 1;
        let Ok(base) = u32::try_from(self.nodes.len()) else {
            return false;
        };
        if extra > 0
            && self
                .nodes
                .len()
                .checked_add(extra)
                .is_none_or(|n| n > u32::MAX as usize)
        {
            return false;
        }

        let old_first = if target.is_dir() && target.child_len > 0 {
            target.first_child
        } else {
            0
        };
        let old_len = if target.is_dir() { target.child_len } else { 0 };
        let kept_name = target.name.clone();

        // ponytail: old descendants stay in the arena until the next full scan; ids are never reused.
        if old_len > 0 {
            let mut stack: Vec<NodeId> = (old_first..old_first.saturating_add(old_len)).collect();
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
        }

        let mut sub_iter = sub.nodes.into_iter();
        let Some(sub_root) = sub_iter.next() else {
            return false;
        };

        let mut ext_remap = vec![0u32; sub.exts.len()];
        let root_ext = if sub.exts.len() > 1 || !sub_root.is_dir() {
            let mut self_ext_map: HashMap<Box<str>, u32> = self
                .exts
                .iter()
                .enumerate()
                .filter_map(|(i, e)| u32::try_from(i).ok().map(|idx| (e.clone(), idx)))
                .collect();
            for (sub_idx, ext) in sub.exts.iter().enumerate().skip(1) {
                if let Some(&existing) = self_ext_map.get(ext.as_ref()) {
                    ext_remap[sub_idx] = existing;
                } else if let Ok(new_idx) = u32::try_from(self.exts.len()) {
                    self.exts.push(ext.clone());
                    self_ext_map.insert(ext.clone(), new_idx);
                    ext_remap[sub_idx] = new_idx;
                }
            }
            if sub_root.is_dir() {
                0
            } else {
                intern_ext(false, &kept_name, &mut self.exts, &mut self_ext_map)
            }
        } else {
            0
        };

        let node = &mut self.nodes[id as usize];
        node.size = sub_root.size;
        node.allocated = sub_root.allocated;
        node.modified = sub_root.modified;
        node.files = sub_root.files;
        node.dirs = sub_root.dirs;
        node.first_child = if sub_root.child_len > 0 {
            base + sub_root.first_child - 1
        } else {
            0
        };
        node.child_len = sub_root.child_len;
        node.ext = root_ext;
        node.flags = sub_root.flags;

        self.nodes.reserve(extra);
        for mut n in sub_iter {
            n.parent = if n.parent == 0 {
                id
            } else {
                base + n.parent - 1
            };
            n.first_child = if n.child_len > 0 {
                base + n.first_child - 1
            } else {
                0
            };
            n.ext = ext_remap.get(n.ext as usize).copied().unwrap_or(0);
            self.nodes.push(n);
        }

        let mut anc = self.nodes[id as usize].parent;
        while anc != NO_PARENT {
            let idx = anc as usize;
            if idx >= self.nodes.len() {
                break;
            }
            aggregate_dir(&mut self.nodes, idx);
            anc = self.nodes[idx].parent;
        }
        true
    }

    /// Write `id` and its live subtree as UTF-8 CSV (with BOM and CRLF line ends) in pre-order.
    ///
    /// Returns the number of data rows written; unknown or removed `id` writes only the header.
    ///
    /// # Errors
    ///
    /// Returns any I/O error from `out`.
    pub fn write_csv(
        &self,
        id: NodeId,
        out: &mut impl std::io::Write,
        tz_offset_min: i32,
    ) -> std::io::Result<u64> {
        out.write_all(b"\xEF\xBB\xBFPath,Size,Allocated,Modified,Files,Folders\r\n")?;
        if self.get_live(id).is_none() {
            return Ok(0);
        }

        enum Step {
            Enter { id: NodeId, is_start: bool },
            Leave { prev_len: usize },
        }

        let sep = std::path::MAIN_SEPARATOR;
        let mut path_buf = self
            .path(id)
            .map(|p| p.to_string_lossy().into_owned())
            .unwrap_or_default();
        let mut stack = vec![Step::Enter { id, is_start: true }];
        let mut kids: Vec<NodeId> = Vec::new();
        let mut rows = 0u64;

        while let Some(step) = stack.pop() {
            match step {
                Step::Leave { prev_len } => {
                    path_buf.truncate(prev_len);
                }
                Step::Enter { id: cur, is_start } => {
                    let node = &self.nodes[cur as usize];
                    if node.is_removed() {
                        continue;
                    }
                    let prev_len = path_buf.len();
                    if !is_start {
                        if !path_buf.ends_with(sep) {
                            path_buf.push(sep);
                        }
                        path_buf.push_str(&node.name);
                    }

                    let trailing_sep = (node.is_dir() && !path_buf.ends_with(sep)).then_some(sep);
                    write_csv_quoted(out, &path_buf, trailing_sep)?;
                    write!(out, ",{},{}", node.size, node.allocated)?;
                    out.write_all(b",")?;
                    if node.modified != 0 {
                        write!(
                            out,
                            "{}",
                            crate::query::format_local_ms(node.modified, tz_offset_min)
                        )?;
                    }
                    if node.is_dir() {
                        write!(out, ",{},{}\r\n", node.files, node.dirs)?;
                    } else {
                        out.write_all(b",,\r\n")?;
                    }
                    rows += 1;

                    if node.is_dir() && node.child_len > 0 {
                        kids.clear();
                        for cid in node.child_range() {
                            if !self.nodes[cid].is_removed() {
                                kids.push(cid as NodeId);
                            }
                        }
                        if !kids.is_empty() {
                            kids.sort_by(|&a, &b| {
                                let na = &self.nodes[a as usize];
                                let nb = &self.nodes[b as usize];
                                nb.allocated
                                    .cmp(&na.allocated)
                                    .then_with(|| nb.size.cmp(&na.size))
                                    .then_with(|| na.name.cmp(&nb.name))
                            });
                            if !is_start {
                                stack.push(Step::Leave { prev_len });
                            }
                            for &cid in kids.iter().rev() {
                                stack.push(Step::Enter {
                                    id: cid,
                                    is_start: false,
                                });
                            }
                            continue;
                        }
                    }

                    if !is_start {
                        path_buf.truncate(prev_len);
                    }
                }
            }
        }

        Ok(rows)
    }
}

fn write_csv_quoted(
    out: &mut impl std::io::Write,
    s: &str,
    trailing_sep: Option<char>,
) -> std::io::Result<()> {
    out.write_all(b"\"")?;
    if !s.contains('"') {
        out.write_all(s.as_bytes())?;
    } else {
        let mut rest = s;
        while let Some(pos) = rest.find('"') {
            out.write_all(&rest.as_bytes()[..pos])?;
            out.write_all(b"\"\"")?;
            rest = &rest[pos + 1..];
        }
        out.write_all(rest.as_bytes())?;
    }
    if let Some(sep) = trailing_sep {
        let mut buf = [0u8; 4];
        out.write_all(sep.encode_utf8(&mut buf).as_bytes())?;
    }
    out.write_all(b"\"")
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

/// Delete a file or directory under `root` after verifying [`check_deletable`].
///
/// `canon_root` is where `root` resolved to during the scan ([`Tree::canon_root`]).
///
/// When `permanent` is `false`, moves the target to the OS Recycle Bin via `trash::delete`.
/// When `permanent` is `true`, deletes directly without following symlinks, junctions, or mount
/// points.
///
/// # Errors
///
/// Returns an error if `path` is outside `root`, [`check_deletable`] rejects the path, handle
/// verification fails, or deletion fails.
pub fn delete_path(
    root: &Path,
    canon_root: &Path,
    path: &Path,
    permanent: bool,
    prot: &util::ProtectedWin,
) -> Result<(), String> {
    let rel = path
        .strip_prefix(root)
        .map_err(|_| format!("refusing path outside scan root: {}", path.display()))?;
    if rel.as_os_str().is_empty()
        || !rel
            .components()
            .all(|c| matches!(c, std::path::Component::Normal(_)))
    {
        return Err(format!(
            "refusing path outside scan root: {}",
            path.display()
        ));
    }

    check_deletable(path, prot)?;

    #[cfg(windows)]
    {
        let expected = canon_root.join(rel);
        let check_final_depth = |resolved: &str| {
            let min_comps = if resolved.starts_with(r"\\") { 3 } else { 2 };
            util::check_win_depth(resolved, prot, min_comps)
        };

        if permanent {
            let mut stats = util::CleanStats::default();
            let ok = crate::safe_delete::delete_entry_checked(
                path,
                &expected,
                &mut stats,
                crate::safe_delete::LinkPolicy::NameSurrogatesOnly,
                check_final_depth,
            )?;
            if !ok {
                return Err(format!(
                    "could not delete {}: {} item(s) in use or access denied; the rest was deleted, scan again to refresh",
                    path.display(),
                    stats.skipped.max(1)
                ));
            }
        } else {
            let parent = path
                .parent()
                .ok_or_else(|| format!("cannot determine parent of {}", path.display()))?;
            let name = path
                .file_name()
                .ok_or_else(|| format!("cannot determine name of {}", path.display()))?;
            let rel_parent = rel.parent().unwrap_or_else(|| Path::new(""));
            let allow_root_reparse = rel_parent.as_os_str().is_empty();
            let expected_parent = canon_root.join(rel_parent);
            let _parent_lock = crate::safe_delete::lock_parent_dir(
                parent,
                &expected_parent,
                allow_root_reparse,
                crate::win::is_admin(),
                |final_parent| {
                    let final_target = PathBuf::from(final_parent).join(name);
                    check_final_depth(&final_target.to_string_lossy())
                },
            )?;
            // trash::delete works by path; the lock keeps that path pointing at this parent. The item
            // itself can still be replaced, but only by something else from the same folder.
            trash::delete(&expected)
                .map_err(|e| format!("failed to move {} to trash: {e}", path.display()))?;
        }
        Ok(())
    }

    #[cfg(not(windows))]
    {
        let _ = canon_root;
        fs::symlink_metadata(path).map_err(|e| format!("cannot stat {}: {e}", path.display()))?;

        if permanent {
            let mut stats = util::CleanStats::default();
            if !util::delete_entry_with(path, &mut stats, util::is_link) {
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

        Ok(())
    }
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
                std::env::temp_dir().join(format!("cleania_analyze_{tag}_{pid}_{seq}_{nanos}"));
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

        let cluster = volume_cluster_size(fixture.path());
        let big_alloc = round_up_cluster(70_000, cluster);
        let alpha_alloc = 4 * cluster;
        let beta_alloc = cluster + 3 * big_alloc;
        let root_alloc = alpha_alloc + beta_alloc;

        let expected_files = if cfg!(unix) { 9 } else { 8 };
        let root_view = tree.view(root_id).expect("root view");
        assert_eq!(root_view.name, fixture.path().to_string_lossy());
        assert!(root_view.is_dir);
        assert_eq!(root_view.size, 210_850);
        assert_eq!(root_view.allocated, root_alloc);
        assert_eq!(root_view.files, expected_files);
        assert_eq!(root_view.dirs, 4);
        assert!(root_view.has_children);
        assert_eq!(root_view.ext, "");

        // Children ordered by allocated desc, then logical size desc, then name.
        let top = tree.children(root_id);
        let top_names: Vec<&str> = top.iter().map(|n| n.name.as_str()).collect();
        if cfg!(unix) {
            assert_eq!(top_names, vec!["beta", "alpha", "dir_link", "empty_dir"]);
        } else {
            assert_eq!(top_names, vec!["beta", "alpha", "empty_dir"]);
        }
        assert_eq!(top[0].size, 210_100);
        assert_eq!(top[0].allocated, beta_alloc);
        assert_eq!(top[1].size, 750);
        assert_eq!(top[1].allocated, alpha_alloc);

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

        // extensions totals sorted by allocated bytes desc.
        let exts = tree.extensions(root_id);
        assert_eq!(
            exts,
            vec![
                ExtStat {
                    ext: "bin".into(),
                    bytes: 3 * big_alloc,
                    files: 3,
                },
                ExtStat {
                    ext: "txt".into(),
                    bytes: 3 * cluster,
                    files: 3,
                },
                ExtStat {
                    ext: "".into(),
                    bytes: cluster,
                    files: if cfg!(unix) { 2 } else { 1 },
                },
                ExtStat {
                    ext: "log".into(),
                    bytes: cluster,
                    files: 1,
                },
            ]
        );

        // search case-insensitivity across files and dirs.
        let hits = tree.search(root_id, "BIG", 10, 0).unwrap();
        assert_eq!(hits.len(), 1);
        assert_eq!(hits[0].node.name, "big.LOG");
        let dir_hits = tree.search(root_id, "ALP", 10, 0).unwrap();
        assert_eq!(dir_hits.len(), 1);
        assert!(dir_hits[0].node.is_dir);
        assert_eq!(dir_hits[0].node.name, "alpha");

        // The query syntax sees real sizes, kinds and full paths.
        let names = |q: &str| -> Vec<String> {
            let hits = tree.search(root_id, q, 10, 0).unwrap();
            hits.into_iter().map(|h| h.node.name).collect()
        };
        assert_eq!(names("*.bin >=70000").len(), 3);
        assert_eq!(names("=folder >200000"), ["beta"]);
        #[cfg(windows)]
        {
            assert_eq!(names(r"\beta\ *.bin").len(), 3);
            assert_eq!(names(r"\beta\").len(), 4);
            // alpha holds 4 files and 1 folder in total, across two levels.
            assert_eq!(names(r"\alpha\").len(), 5);
            assert_eq!(names(r"\alpha\nested\big.LOG"), ["big.LOG"]);
        }
        assert!(tree.search(root_id, ">abc", 10, 0).is_err());

        // treemap min_bytes pruning (allocated) and depth 0.
        let tm_depth0 = tree.treemap(root_id, 0, 0).expect("depth0 treemap");
        assert!(tm_depth0.children.is_empty());
        assert_eq!(tm_depth0.size, root_alloc);

        let tm_pruned = tree
            .treemap(root_id, 2, alpha_alloc + 1)
            .expect("pruned treemap");
        assert_eq!(tm_pruned.children.len(), 1);
        assert_eq!(tm_pruned.children[0].name, "beta");
        assert_eq!(tm_pruned.children[0].children.len(), 3);
        assert!(
            tm_pruned.children[0]
                .children
                .iter()
                .all(|c| c.size == big_alloc)
        );

        // remove() cannot remove root.
        assert_eq!(tree.remove(root_id), 0);

        // remove(nested_id) subtracts 550 logical bytes, 2*cluster allocated, 2 files, 1 dir from alpha and root.
        assert_eq!(tree.remove(nested_id), 2 * cluster);
        assert_eq!(tree.remove(nested_id), 0);
        assert!(tree.view(nested_id).is_none());
        assert!(tree.view(big_log_id).is_none());
        assert!(tree.path(big_log_id).is_none());
        assert_eq!(tree.remove(big_log_id), 0);

        let alpha_after = tree.view(alpha_id).expect("alpha after remove");
        assert_eq!(alpha_after.size, 200);
        assert_eq!(alpha_after.allocated, 2 * cluster);
        assert_eq!(alpha_after.files, 2);
        assert_eq!(alpha_after.dirs, 0);

        let root_after = tree.view(root_id).expect("root after remove");
        assert_eq!(root_after.size, 210_300);
        assert_eq!(root_after.allocated, root_alloc - 2 * cluster);
        assert_eq!(root_after.files, expected_files - 2);
        assert_eq!(root_after.dirs, 3);
        assert!(tree.children(alpha_id).iter().all(|c| c.id != nested_id));
    }

    #[test]
    fn test_scan_cancel_and_missing_root() {
        let fixture = build_fixture("cancel");

        let cancelled = AtomicBool::new(true);
        let err = scan(fixture.path(), &cancelled, |_| {}).unwrap_err();
        assert_eq!(err, "scan cancelled");

        let not_cancelled = AtomicBool::new(false);
        let missing = fixture.path().join("does_not_exist");
        assert!(scan(&missing, &not_cancelled, |_| {}).is_err());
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
        let canon = PathBuf::from(util::canon_win(&fixture.path().to_string_lossy()).unwrap());
        delete_path(fixture.path(), &canon, &target, true, &prot)
            .expect("permanent delete fixture file");
        assert!(!target.exists());

        #[cfg(not(windows))]
        assert!(delete_path(fixture.path(), fixture.path(), Path::new("/"), true, &prot).is_err());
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
            allocated: 4096,
            cloud: true,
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
        assert!(json.contains("\"allocated\":4096"));
        assert!(json.contains("\"cloud\":true"));
        assert!(json.contains("\"path\":\"/tmp/a.txt\""));
    }

    #[test]
    fn test_allocated_aggregation_ordering_and_remove() {
        let dir = TempDirGuard::new("alloc_order");
        let root_path = dir.path();
        let cluster = volume_cluster_size(root_path);
        let two_cluster_len = (cluster as usize) + 100;

        write_bytes(
            &root_path.join("big_dir/two_clusters.bin"),
            &vec![b'X'; two_cluster_len],
        );
        write_bytes(&root_path.join("same_dir/a_small.txt"), &[b'1'; 10]);
        write_bytes(&root_path.join("same_dir/z_bigger.txt"), &[b'2'; 500]);
        write_bytes(&root_path.join("same_dir/b_tie.txt"), &[b'3'; 200]);
        write_bytes(&root_path.join("same_dir/a_tie.txt"), &[b'4'; 200]);
        write_bytes(&root_path.join("same_dir/empty.txt"), &[]);

        let cancel = AtomicBool::new(false);
        let mut tree = scan(root_path, &cancel, |_| {}).expect("scan alloc fixture");
        let root_id = tree.root();

        let top = tree.children(root_id);
        let top_names: Vec<&str> = top.iter().map(|n| n.name.as_str()).collect();
        // same_dir has 4 non-empty files (4 * cluster) > big_dir (2 * cluster), even though big_dir has larger logical size!
        assert_eq!(top_names, vec!["same_dir", "big_dir"]);
        let same_dir = &top[0];
        let big_dir = &top[1];
        assert_eq!(same_dir.allocated, 4 * cluster);
        assert_eq!(same_dir.size, 910);
        assert_eq!(big_dir.allocated, 2 * cluster);
        assert_eq!(big_dir.size, two_cluster_len as u64);

        let same_kids = tree.children(same_dir.id);
        let same_names: Vec<&str> = same_kids.iter().map(|n| n.name.as_str()).collect();
        assert_eq!(
            same_names,
            vec![
                "z_bigger.txt",
                "a_tie.txt",
                "b_tie.txt",
                "a_small.txt",
                "empty.txt",
            ]
        );

        let tm = tree.treemap(same_dir.id, 1, 1).expect("treemap same_dir");
        assert_eq!(tm.size, 4 * cluster);
        let tm_names: Vec<&str> = tm.children.iter().map(|c| c.name.as_str()).collect();
        assert_eq!(
            tm_names,
            vec!["z_bigger.txt", "a_tie.txt", "b_tie.txt", "a_small.txt"]
        );
        assert!(tm.children.iter().all(|c| c.size == cluster));

        let largest = tree.largest_files(root_id, 10, None);
        let largest_names: Vec<&str> = largest.iter().map(|f| f.node.name.as_str()).collect();
        assert_eq!(
            largest_names,
            vec![
                "two_clusters.bin",
                "z_bigger.txt",
                "a_tie.txt",
                "b_tie.txt",
                "a_small.txt",
                "empty.txt",
            ]
        );

        let search_hits = tree.search(root_id, ".txt", 10, 0).unwrap();
        let search_names: Vec<&str> = search_hits.iter().map(|f| f.node.name.as_str()).collect();
        assert_eq!(
            search_names,
            vec![
                "z_bigger.txt",
                "a_tie.txt",
                "b_tie.txt",
                "a_small.txt",
                "empty.txt",
            ]
        );

        let removed_alloc = tree.remove(same_dir.id);
        assert_eq!(removed_alloc, 4 * cluster);
        let root_after = tree.view(root_id).expect("root after remove");
        assert_eq!(root_after.allocated, 2 * cluster);
        assert_eq!(root_after.size, two_cluster_len as u64);
    }

    #[test]
    fn test_cloud_flag_propagation_in_bfs() {
        let root_raw = RawNode {
            name: Box::from("root"),
            size: 0,
            allocated: 0,
            modified: 0,
            is_dir: true,
            cloud: false,
            children: Box::new([
                RawNode {
                    name: Box::from("cloud_dir"),
                    size: 0,
                    allocated: 0,
                    modified: 0,
                    is_dir: true,
                    cloud: true,
                    children: Box::new([RawNode {
                        name: Box::from("inside.txt"),
                        size: 100,
                        allocated: 4096,
                        modified: 0,
                        is_dir: false,
                        cloud: false,
                        children: Box::new([]),
                    }]),
                },
                RawNode {
                    name: Box::from("plain_dir"),
                    size: 0,
                    allocated: 0,
                    modified: 0,
                    is_dir: true,
                    cloud: false,
                    children: Box::new([RawNode {
                        name: Box::from("plain.txt"),
                        size: 100,
                        allocated: 4096,
                        modified: 0,
                        is_dir: false,
                        cloud: false,
                        children: Box::new([]),
                    }]),
                },
            ]),
        };

        let tree = flatten_and_aggregate(PathBuf::from("/root"), root_raw, 5).expect("build tree");
        assert!(tree.view(tree.root()).expect("root").cloud);
        let top = tree.children(tree.root());
        let cloud_dir = top
            .iter()
            .find(|n| n.name == "cloud_dir")
            .expect("cloud_dir");
        let plain_dir = top
            .iter()
            .find(|n| n.name == "plain_dir")
            .expect("plain_dir");
        assert!(cloud_dir.cloud);
        assert!(!plain_dir.cloud);
        assert!(tree.children(cloud_dir.id)[0].cloud);
        assert!(!tree.children(plain_dir.id)[0].cloud);
    }

    #[cfg(unix)]
    #[test]
    fn test_permanent_delete_dir_with_symlink_preserves_target() {
        use std::os::unix::fs::symlink;

        let dir = TempDirGuard::new("del_sym");
        let root = dir.path();
        let target_dir = root.join("target_dir");
        let target_file = root.join("target_file.txt");
        let secret = target_dir.join("secret.txt");
        write_bytes(&secret, b"keep-me");
        write_bytes(&target_file, b"keep-file");

        let victim = root.join("victim");
        write_bytes(&victim.join("real.txt"), b"gone");
        symlink(&target_dir, victim.join("link_dir")).expect("symlink dir");
        symlink(&target_file, victim.join("link_file")).expect("symlink file");

        delete_path(root, root, &victim, true, &empty_prot()).expect("delete victim dir");

        assert!(!victim.exists());
        assert_eq!(
            fs::read(&secret).expect("target dir file intact"),
            b"keep-me"
        );
        assert_eq!(
            fs::read(&target_file).expect("target file intact"),
            b"keep-file"
        );
    }

    fn dump_subtree(
        tree: &Tree,
        id: NodeId,
        rel: &str,
        out: &mut Vec<(String, bool, u64, u64, u64, u64, String)>,
    ) {
        let v = tree.view(id).expect("live node");
        out.push((
            rel.to_string(),
            v.is_dir,
            v.size,
            v.allocated,
            v.files,
            v.dirs,
            v.ext,
        ));
        for child in tree.children(id) {
            let child_rel = if rel.is_empty() {
                child.name.clone()
            } else {
                format!("{rel}/{}", child.name)
            };
            dump_subtree(tree, child.id, &child_rel, out);
        }
    }

    #[test]
    fn test_graft_matches_fresh_scan_and_edge_cases() {
        let fixture = build_fixture("graft");
        let root = fixture.path();
        let cancel = AtomicBool::new(false);

        let mut tree = scan(root, &cancel, |_| {}).expect("initial scan");
        let top = tree.children(tree.root());
        let alpha_id = top.iter().find(|n| n.name == "alpha").expect("alpha").id;
        let beta_id = top.iter().find(|n| n.name == "beta").expect("beta").id;
        let old_nested_id = tree
            .children(alpha_id)
            .into_iter()
            .find(|n| n.name == "nested")
            .expect("nested")
            .id;
        let old_big_log_id = tree
            .children(old_nested_id)
            .into_iter()
            .find(|n| n.name == "big.LOG")
            .expect("big.LOG")
            .id;

        // Reject id 0 without mutating.
        let dummy = scan(&root.join("alpha"), &cancel, |_| {}).expect("dummy scan");
        assert!(!tree.graft(0, dummy));
        assert!(tree.view(old_nested_id).is_some());

        // Mutate alpha: add file with new ext, change existing file, delete file, add nested dir.
        write_bytes(&root.join("alpha/new_data.parquet"), &[b'P'; 5000]);
        write_bytes(&root.join("alpha/dup_a.txt"), &[b'A'; 9000]);
        fs::remove_file(root.join("alpha/diff_same.txt")).expect("delete diff_same.txt");
        write_bytes(&root.join("alpha/deep/sub/extra.rs"), &[b'R'; 300]);

        let sub = scan(&root.join("alpha"), &cancel, |_| {}).expect("rescan alpha");
        assert!(tree.graft(alpha_id, sub));

        // Old descendants are dead, unrelated sibling keeps its id.
        assert!(tree.view(old_nested_id).is_none());
        assert!(tree.view(old_big_log_id).is_none());
        assert!(tree.view(beta_id).is_some());
        assert_eq!(tree.view(beta_id).expect("beta").name, "beta");

        // New extension appears in extensions().
        assert!(
            tree.extensions(tree.root())
                .iter()
                .any(|e| e.ext == "parquet")
        );
        assert!(tree.extensions(alpha_id).iter().any(|e| e.ext == "rs"));

        // Compare every total and full listing against a fresh scan.
        let fresh = scan(root, &cancel, |_| {}).expect("fresh scan");
        let mut grafted_list = Vec::new();
        let mut fresh_list = Vec::new();
        dump_subtree(&tree, tree.root(), "", &mut grafted_list);
        dump_subtree(&fresh, fresh.root(), "", &mut fresh_list);
        assert_eq!(grafted_list, fresh_list);
        assert_eq!(tree.extensions(tree.root()), fresh.extensions(fresh.root()));

        // Graft a second time after emptying alpha.
        fs::remove_dir_all(root.join("alpha")).expect("clear alpha");
        fs::create_dir_all(root.join("alpha")).expect("recreate empty alpha");
        let empty_sub = scan(&root.join("alpha"), &cancel, |_| {}).expect("rescan empty alpha");
        assert!(tree.graft(alpha_id, empty_sub));

        let alpha_view = tree.view(alpha_id).expect("empty alpha");
        assert_eq!(alpha_view.size, 0);
        assert_eq!(alpha_view.allocated, 0);
        assert_eq!(alpha_view.files, 0);
        assert_eq!(alpha_view.dirs, 0);
        assert!(!alpha_view.has_children);
        assert!(tree.children(alpha_id).is_empty());

        let fresh_after_empty = scan(root, &cancel, |_| {}).expect("fresh scan after empty");
        let mut grafted_list2 = Vec::new();
        let mut fresh_list2 = Vec::new();
        dump_subtree(&tree, tree.root(), "", &mut grafted_list2);
        dump_subtree(
            &fresh_after_empty,
            fresh_after_empty.root(),
            "",
            &mut fresh_list2,
        );
        assert_eq!(grafted_list2, fresh_list2);
    }

    #[test]
    fn test_write_csv_exact_output_and_unknown_id() {
        let sep = std::path::MAIN_SEPARATOR;
        let root_path = PathBuf::from(format!("{sep}root"));
        let root_raw = RawNode {
            name: Box::from("root"),
            size: 0,
            allocated: 0,
            modified: 0,
            is_dir: true,
            cloud: false,
            children: Box::new([
                RawNode {
                    name: Box::from("sub\"dir"),
                    size: 0,
                    allocated: 0,
                    modified: 0,
                    is_dir: true,
                    cloud: false,
                    children: Box::new([
                        RawNode {
                            name: Box::from("a\"b.txt"),
                            size: 10,
                            allocated: 4096,
                            modified: 0,
                            is_dir: false,
                            cloud: false,
                            children: Box::new([]),
                        },
                        RawNode {
                            name: Box::from("gone.txt"),
                            size: 99,
                            allocated: 8192,
                            modified: 0,
                            is_dir: false,
                            cloud: false,
                            children: Box::new([]),
                        },
                    ]),
                },
                RawNode {
                    name: Box::from("top.bin"),
                    size: 500,
                    allocated: 4096,
                    modified: 1_704_067_200_000, // 2024-01-01 00:00:00 UTC
                    is_dir: false,
                    cloud: false,
                    children: Box::new([]),
                },
            ]),
        };

        let mut tree = flatten_and_aggregate(root_path, root_raw, 5).expect("build csv tree");
        let sub_id = tree
            .children(tree.root())
            .into_iter()
            .find(|n| n.name == "sub\"dir")
            .expect("sub dir")
            .id;
        let gone_id = tree
            .children(sub_id)
            .into_iter()
            .find(|n| n.name == "gone.txt")
            .expect("gone.txt")
            .id;
        assert!(tree.remove(gone_id) > 0);

        let mut buf = Vec::new();
        let rows = tree.write_csv(tree.root(), &mut buf, 0).expect("write_csv");
        assert_eq!(rows, 4);
        let text = String::from_utf8(buf).expect("utf8 csv");
        let expected = format!(
            "\u{FEFF}Path,Size,Allocated,Modified,Files,Folders\r\n\
\"{sep}root{sep}\",510,8192,2024-01-01 00:00:00,2,1\r\n\
\"{sep}root{sep}top.bin\",500,4096,2024-01-01 00:00:00,,\r\n\
\"{sep}root{sep}sub\"\"dir{sep}\",10,4096,,1,0\r\n\
\"{sep}root{sep}sub\"\"dir{sep}a\"\"b.txt\",10,4096,,,\r\n"
        );
        assert_eq!(text, expected);

        // Unknown id writes only the header and returns 0 rows.
        let mut unknown_buf = Vec::new();
        let unknown_rows = tree
            .write_csv(9999, &mut unknown_buf, 0)
            .expect("write_csv unknown");
        assert_eq!(unknown_rows, 0);
        assert_eq!(
            String::from_utf8(unknown_buf).expect("utf8"),
            "\u{FEFF}Path,Size,Allocated,Modified,Files,Folders\r\n"
        );
    }

    #[test]
    fn scan_dir_sums_weight_exactly() {
        let root = std::env::temp_dir().join(format!(
            "cleania_walk_weight_{}_{}",
            std::process::id(),
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        let a = root.join("a");
        let b = root.join("b");
        let empty = root.join("empty");
        fs::create_dir_all(a.join("deep")).unwrap();
        fs::create_dir_all(&b).unwrap();
        fs::create_dir_all(&empty).unwrap();
        fs::write(a.join("f1.txt"), b"hello").unwrap();
        fs::write(a.join("deep").join("f2.txt"), b"world").unwrap();
        fs::write(b.join("f3.txt"), b"!").unwrap();

        let on_progress = |_: &ScanProgress| {};
        let reporter = ScanReporter::new(&on_progress);
        let cancel = AtomicBool::new(false);
        scan_dir(&root, 4096, false, WALK_WEIGHT, &cancel, &reporter).unwrap();
        let _ = fs::remove_dir_all(&root);
        assert_eq!(reporter.done.load(Ordering::Relaxed), WALK_WEIGHT);
    }
}
