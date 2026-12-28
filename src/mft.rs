//! Direct NTFS 3.1 Master File Table (`$MFT`) reader for fast whole-volume scanning.
//!
//! All parsing and tree-assembly logic is platform-independent so it can be unit-tested on Linux.
//! Only raw volume opening (`\\.\X:`) is gated to `#[cfg(windows)]`.

use crate::analyze::{self, NodeSpec, PROGRESS_INTERVAL_MS, ScanProgress, Tree};
use std::collections::BTreeMap;
use std::io::{self, Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Instant;

const USA_SECTOR_SIZE: usize = 512;
const TARGET_CHUNK_BYTES: u64 = 4 * 1024 * 1024;
const MAX_CLUSTER_SIZE: u64 = 64 * 1024 * 1024;
const MAX_RECORD_SIZE: usize = 65_536;
const ROOT_RECORD: usize = 5;
const METAFILE_LIMIT: usize = 16;

const ATTR_STD_INFO: u32 = 0x10;
const ATTR_ATTR_LIST: u32 = 0x20;
const ATTR_FILE_NAME: u32 = 0x30;
const ATTR_DATA: u32 = 0x80;
const ATTR_REPARSE_POINT: u32 = 0xC0;
const ATTR_END: u32 = 0xFFFF_FFFF;

const MFT_FLAG_IN_USE: u16 = 0x0001;
const MFT_FLAG_DIR: u16 = 0x0002;
const FILE_ATTR_REPARSE_POINT: u32 = 0x0400;
const REPARSE_TAG_SURROGATE: u32 = 0x2000_0000;
const ATTR_FLAG_COMPRESSED_OR_SPARSE: u16 = 0x80FF;

const NS_DOS: u8 = 2;
const REF_RECORD_MASK: u64 = 0x0000_FFFF_FFFF_FFFF;

const ENTRY_IN_USE: u16 = 1 << 0;
const ENTRY_IS_DIR: u16 = 1 << 1;
const ENTRY_IS_REPARSE: u16 = 1 << 2;
const ENTRY_NAME_IS_DOS: u16 = 1 << 3;
const ENTRY_HAS_DATA: u16 = 1 << 4;
const ENTRY_HAS_MTIME: u16 = 1 << 5;
const ENTRY_REPARSE_NOT_LINK: u16 = 1 << 6;
const ENTRY_CLOUD: u16 = 1 << 7;
const ENTRY_TAG_KNOWN: u16 = 1 << 8;
const NO_REC: u32 = u32::MAX;

const FILETIME_EPOCH_MS: i64 = 11_644_473_600_000;
const TICKS_PER_MS: u64 = 10_000;

#[cfg(windows)]
const FILE_SHARE_READ_WRITE: u32 = 1 | 2;

/// Outcome of an MFT volume scan failure: either user cancellation or silent fallback to walk.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum MftError {
    Cancelled,
    Fallback(&'static str),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct BootSector {
    bytes_per_sector: u32,
    cluster_size: u64,
    mft_start_lcn: u64,
    record_size: usize,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct DataRun {
    lcn: Option<u64>,
    clusters: u64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct MftLayout {
    rec0_seq: u16,
    initial_runs: Vec<DataRun>,
    total_records: usize,
    has_attr_list: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct ParsedName {
    parent_rec: u64,
    parent_seq: u16,
    name: Box<str>,
    is_dos: bool,
    /// Copy of the reparse tag kept beside the name, when the entry is a reparse point.
    reparse_tag: Option<u32>,
}

#[derive(Default)]
struct MftEntry {
    name: Option<Box<str>>,
    size: u64,
    allocated: u64,
    modified: i64,
    parent_rec: u32,
    parent_seq: u16,
    seq: u16,
    flags: u16,
}

impl MftEntry {
    #[inline]
    fn is_link(&self) -> bool {
        (self.flags & ENTRY_IS_REPARSE) != 0 && (self.flags & ENTRY_REPARSE_NOT_LINK) == 0
    }

    /// Cloud synced, or a reparse point we couldn't identify: better one warning too many.
    #[inline]
    fn maybe_cloud(&self) -> bool {
        (self.flags & ENTRY_CLOUD) != 0
            || (self.flags & (ENTRY_IS_REPARSE | ENTRY_TAG_KNOWN)) == ENTRY_IS_REPARSE
    }
}

struct ExtensionRecord {
    base_rec: u64,
    base_seq: u16,
    name: Option<ParsedName>,
    size: Option<u64>,
    allocated: u64,
    modified: Option<i64>,
    is_reparse: bool,
    reparse_tag: Option<u32>,
    mft_runs: Vec<(u64, Vec<DataRun>)>,
}

#[inline]
fn apply_reparse_tag(flags: &mut u16, tag: u32) {
    *flags |= ENTRY_IS_REPARSE | ENTRY_TAG_KNOWN;
    if (tag & REPARSE_TAG_SURROGATE) == 0 {
        *flags |= ENTRY_REPARSE_NOT_LINK;
    }
    if crate::util::is_cloud_reparse_tag(tag) {
        *flags |= ENTRY_CLOUD;
    }
}

enum ParsedRecord {
    Base(MftEntry),
    Extension(ExtensionRecord),
}

#[inline]
fn u8_at(buf: &[u8], off: usize) -> Option<u8> {
    buf.get(off).copied()
}

#[inline]
fn u16_at(buf: &[u8], off: usize) -> Option<u16> {
    let end = off.checked_add(2)?;
    let bytes: [u8; 2] = buf.get(off..end)?.try_into().ok()?;
    Some(u16::from_le_bytes(bytes))
}

#[inline]
fn u32_at(buf: &[u8], off: usize) -> Option<u32> {
    let end = off.checked_add(4)?;
    let bytes: [u8; 4] = buf.get(off..end)?.try_into().ok()?;
    Some(u32::from_le_bytes(bytes))
}

#[inline]
fn u64_at(buf: &[u8], off: usize) -> Option<u64> {
    let end = off.checked_add(8)?;
    let bytes: [u8; 8] = buf.get(off..end)?.try_into().ok()?;
    Some(u64::from_le_bytes(bytes))
}

/// Return the uppercase drive letter when `path` is a Windows volume root (`X:\`, `X:`, or with
/// a `\\?\` verbatim prefix).
pub(crate) fn volume_root_drive(path: &Path) -> Option<char> {
    let s = path.to_str()?;
    let (rest, verbatim) = match s.strip_prefix(r"\\?\") {
        Some(r) => (r, true),
        None => (s, false),
    };
    let bytes = rest.as_bytes();
    if bytes.len() < 2 || !bytes[0].is_ascii_alphabetic() || bytes[1] != b':' {
        return None;
    }
    match &bytes[2..] {
        [] | [b'\\'] => Some((bytes[0] as char).to_ascii_uppercase()),
        [b'/'] if !verbatim => Some((bytes[0] as char).to_ascii_uppercase()),
        _ => None,
    }
}

/// Convert a Windows `FILETIME` (100 ns ticks since 1601-01-01 UTC) to Unix milliseconds.
fn filetime_to_unix_ms(ft: u64) -> i64 {
    if ft == 0 {
        return 0;
    }
    let ms_since_1601 = (ft / TICKS_PER_MS) as i64;
    ms_since_1601.saturating_sub(FILETIME_EPOCH_MS)
}

impl BootSector {
    fn parse(buf: &[u8]) -> Option<Self> {
        if buf.len() < 512 || buf.get(0x03..0x0B)? != b"NTFS    " {
            return None;
        }
        let bytes_per_sector = u16_at(buf, 0x0B)?;
        if bytes_per_sector < 512 || !bytes_per_sector.is_power_of_two() {
            return None;
        }
        let raw_spc = u8_at(buf, 0x0D)?;
        let sectors_per_cluster = if raw_spc == 0 {
            return None;
        } else if raw_spc <= 0x80 {
            u64::from(raw_spc)
        } else {
            let exp = u32::from(raw_spc.wrapping_neg());
            if exp > 24 {
                return None;
            }
            1u64 << exp
        };
        let cluster_size = u64::from(bytes_per_sector).checked_mul(sectors_per_cluster)?;
        if !(512..=MAX_CLUSTER_SIZE).contains(&cluster_size) {
            return None;
        }
        let mft_start_lcn = u64_at(buf, 0x30)?;
        mft_start_lcn.checked_mul(cluster_size)?;

        let raw_cpr = u8_at(buf, 0x40)? as i8;
        let rec_size_u64 = if raw_cpr == 0 {
            return None;
        } else if raw_cpr > 0 {
            u64::from(raw_cpr as u8).checked_mul(cluster_size)?
        } else {
            let exp = u32::from(raw_cpr.unsigned_abs());
            if exp > 20 {
                return None;
            }
            1u64 << exp
        };
        let record_size = usize::try_from(rec_size_u64).ok()?;
        if !(USA_SECTOR_SIZE..=MAX_RECORD_SIZE).contains(&record_size)
            || !record_size.is_multiple_of(USA_SECTOR_SIZE)
        {
            return None;
        }

        Some(Self {
            bytes_per_sector: u32::from(bytes_per_sector),
            cluster_size,
            mft_start_lcn,
            record_size,
        })
    }
}

/// Validate and apply NTFS update-sequence-array fixups in place.
fn apply_fixups(record: &mut [u8]) -> bool {
    if record.get(0..4) != Some(b"FILE") {
        return false;
    }
    let Some(usa_off) = u16_at(record, 0x04).map(usize::from) else {
        return false;
    };
    let Some(usa_count) = u16_at(record, 0x06).map(usize::from) else {
        return false;
    };
    if usa_count < 2 {
        return false;
    }
    let Some(usa_end) = usa_count
        .checked_mul(2)
        .and_then(|n| usa_off.checked_add(n))
    else {
        return false;
    };
    if usa_end > record.len() {
        return false;
    }
    if (usa_count - 1).checked_mul(USA_SECTOR_SIZE) != Some(record.len()) {
        return false;
    }
    let Some(usn) = record
        .get(usa_off..usa_off + 2)
        .and_then(|s| <[u8; 2]>::try_from(s).ok())
    else {
        return false;
    };

    for i in 1..usa_count {
        let sector_end = i * USA_SECTOR_SIZE;
        if record.get(sector_end - 2..sector_end) != Some(&usn[..]) {
            return false;
        }
    }
    for i in 1..usa_count {
        let entry_off = usa_off + i * 2;
        let Some(repl) = record
            .get(entry_off..entry_off + 2)
            .and_then(|s| <[u8; 2]>::try_from(s).ok())
        else {
            return false;
        };
        let sector_end = i * USA_SECTOR_SIZE;
        let Some(dst) = record.get_mut(sector_end - 2..sector_end) else {
            return false;
        };
        dst.copy_from_slice(&repl);
    }
    true
}

/// Decode an NTFS non-resident data run list into `(Option<lcn>, clusters)` extents.
fn decode_run_list(data: &[u8]) -> Option<Vec<DataRun>> {
    let mut runs = Vec::new();
    let mut pos = 0usize;
    let mut cur_lcn: i64 = 0;

    while let Some(&header) = data.get(pos) {
        pos += 1;
        if header == 0 {
            break;
        }
        let len_size = usize::from(header & 0x0F);
        let off_size = usize::from(header >> 4);
        if len_size == 0 || len_size > 8 || off_size > 8 {
            return None;
        }
        let len_end = pos.checked_add(len_size)?;
        let len_bytes = data.get(pos..len_end)?;
        let mut clusters = 0u64;
        for (i, &b) in len_bytes.iter().enumerate() {
            clusters |= u64::from(b) << (i * 8);
        }
        if clusters == 0 {
            return None;
        }
        pos = len_end;

        let lcn = if off_size == 0 {
            None
        } else {
            let off_end = pos.checked_add(off_size)?;
            let off_bytes = data.get(pos..off_end)?;
            let mut raw = 0u64;
            for (i, &b) in off_bytes.iter().enumerate() {
                raw |= u64::from(b) << (i * 8);
            }
            let sign_bit = 1u64 << (off_size * 8 - 1);
            let rel = if (raw & sign_bit) != 0 && off_size < 8 {
                (raw | (!0u64 << (off_size * 8))) as i64
            } else {
                raw as i64
            };
            pos = off_end;
            cur_lcn = cur_lcn.checked_add(rel)?;
            if cur_lcn < 0 {
                return None;
            }
            Some(cur_lcn as u64)
        };

        runs.push(DataRun { lcn, clusters });
    }

    if runs.is_empty() {
        return None;
    }
    Some(runs)
}

fn resident_value(attr: &[u8]) -> Option<&[u8]> {
    let val_len = usize::try_from(u32_at(attr, 0x10)?).ok()?;
    let val_off = usize::from(u16_at(attr, 0x14)?);
    let end = val_off.checked_add(val_len)?;
    attr.get(val_off..end)
}

/// Decode MFT record 0 to discover the initial runs and total record count of `$MFT`.
fn parse_mft_layout(rec0: &mut [u8], boot: &BootSector) -> Option<MftLayout> {
    if !apply_fixups(rec0) {
        return None;
    }
    let rec0_seq = u16_at(rec0, 0x10)?;
    let flags = u16_at(rec0, 0x16)?;
    if (flags & MFT_FLAG_IN_USE) == 0 {
        return None;
    }
    let mut off = usize::from(u16_at(rec0, 0x14)?);
    let mut has_attr_list = false;
    let mut found: Option<(Vec<DataRun>, u64)> = None;

    while off < rec0.len() {
        let attr_type = u32_at(rec0, off)?;
        if attr_type == ATTR_END {
            break;
        }
        let attr_len = usize::try_from(u32_at(rec0, off + 4)?).ok()?;
        if attr_len < 16 {
            return None;
        }
        let attr_end = off.checked_add(attr_len)?;
        let attr = rec0.get(off..attr_end)?;
        off = attr_end;

        let non_resident = u8_at(attr, 0x08)?;
        let name_len = u8_at(attr, 0x09)?;

        if attr_type == ATTR_ATTR_LIST {
            has_attr_list = true;
        } else if attr_type == ATTR_DATA && name_len == 0 && non_resident != 0 {
            if u64_at(attr, 0x10)? != 0 {
                continue;
            }
            let runs_off = usize::from(u16_at(attr, 0x20)?);
            let real_size = u64_at(attr, 0x30)?;
            let runs = decode_run_list(attr.get(runs_off..)?)?;
            found = Some((runs, real_size));
        }
    }

    let (initial_runs, real_size) = found?;
    let total_clusters = initial_runs
        .iter()
        .try_fold(0u64, |acc, r| acc.checked_add(r.clusters))?;
    let total_run_bytes = total_clusters.checked_mul(boot.cluster_size)?;
    if !has_attr_list && real_size > total_run_bytes {
        return None;
    }
    let total_records_u64 = real_size / u64::try_from(boot.record_size).ok()?;
    if total_records_u64 <= ROOT_RECORD as u64 || u32::try_from(total_records_u64).is_err() {
        return None;
    }
    let total_records = usize::try_from(total_records_u64).ok()?;

    Some(MftLayout {
        rec0_seq,
        initial_runs,
        total_records,
        has_attr_list,
    })
}

fn parse_file_name(val: &[u8]) -> Option<ParsedName> {
    let parent_ref = u64_at(val, 0x00)?;
    let parent_rec = parent_ref & REF_RECORD_MASK;
    let parent_seq = (parent_ref >> 48) as u16;
    let name_chars = usize::from(u8_at(val, 0x40)?);
    if name_chars == 0 {
        return None;
    }
    let namespace = u8_at(val, 0x41)?;
    let name_end = name_chars
        .checked_mul(2)
        .and_then(|bytes| 0x42usize.checked_add(bytes))?;
    let name_bytes = val.get(0x42..name_end)?;

    let mut units = [0u16; 255];
    let target = units.get_mut(..name_chars)?;
    let (pairs, _) = name_bytes.as_chunks::<2>();
    for (dst, &pair) in target.iter_mut().zip(pairs) {
        *dst = u16::from_le_bytes(pair);
    }
    let name = String::from_utf16_lossy(target).into_boxed_str();
    Some(ParsedName {
        parent_rec,
        parent_seq,
        name,
        is_dos: namespace == NS_DOS,
        reparse_tag: u32_at(val, 0x38)
            .filter(|attrs| (attrs & FILE_ATTR_REPARSE_POINT) != 0)
            .and_then(|_| u32_at(val, 0x3C))
            .filter(|&tag| tag != 0),
    })
}

fn parse_record(record: &mut [u8], index: usize) -> Option<ParsedRecord> {
    if !apply_fixups(record) {
        return None;
    }
    let seq = u16_at(record, 0x10)?;
    let mut off = usize::from(u16_at(record, 0x14)?);
    let flags = u16_at(record, 0x16)?;
    if (flags & MFT_FLAG_IN_USE) == 0 {
        return None;
    }
    let is_dir = (flags & MFT_FLAG_DIR) != 0;
    let base_ref = u64_at(record, 0x20)?;
    let _record_num = match u32_at(record, 0x2C) {
        Some(n) if usize::try_from(n).ok() == Some(index) => index,
        _ => index,
    };

    let mut kept_name: Option<ParsedName> = None;
    let mut data_size: Option<u64> = None;
    let mut allocated: u64 = 0;
    let mut modified: Option<i64> = None;
    let mut is_reparse = false;
    let mut reparse_tag: Option<u32> = None;
    let mut name_reparse_tag: Option<u32> = None;
    let is_metafile = if base_ref != 0 {
        (base_ref & REF_RECORD_MASK) < METAFILE_LIMIT as u64
    } else {
        index < METAFILE_LIMIT
    };
    let is_rec0_ext = base_ref != 0 && (base_ref & REF_RECORD_MASK) == 0;
    let mut mft_runs: Vec<(u64, Vec<DataRun>)> = Vec::new();

    while off < record.len() {
        let Some(attr_type) = u32_at(record, off) else {
            break;
        };
        if attr_type == ATTR_END {
            break;
        }
        let Some(attr_len) = u32_at(record, off + 4).and_then(|v| usize::try_from(v).ok()) else {
            break;
        };
        if attr_len < 16 {
            break;
        }
        let Some(attr_end) = off.checked_add(attr_len) else {
            break;
        };
        let Some(attr) = record.get(off..attr_end) else {
            break;
        };
        off = attr_end;

        let Some(non_resident) = u8_at(attr, 0x08) else {
            continue;
        };
        let Some(name_len) = u8_at(attr, 0x09) else {
            continue;
        };

        match attr_type {
            ATTR_STD_INFO if non_resident == 0 => {
                if let Some(val) = resident_value(attr) {
                    if let Some(ft) = u64_at(val, 0x08) {
                        modified = Some(filetime_to_unix_ms(ft));
                    }
                    if let Some(file_attrs) = u32_at(val, 0x20)
                        && (file_attrs & FILE_ATTR_REPARSE_POINT) != 0
                    {
                        is_reparse = true;
                    }
                }
            }
            ATTR_FILE_NAME if non_resident == 0 => {
                if let Some(val) = resident_value(attr)
                    && let Some(parsed) = parse_file_name(val)
                {
                    name_reparse_tag = name_reparse_tag.or(parsed.reparse_tag);
                    let take = match &kept_name {
                        None => true,
                        Some(cur) => cur.is_dos && !parsed.is_dos,
                    };
                    if take {
                        kept_name = Some(parsed);
                    }
                }
            }
            ATTR_DATA => {
                if non_resident == 0 {
                    if name_len == 0
                        && let Some(val_len) = u32_at(attr, 0x10)
                        && let Some(val_off) = u16_at(attr, 0x14).map(usize::from)
                        && let Ok(len_usize) = usize::try_from(val_len)
                        && val_off
                            .checked_add(len_usize)
                            .is_some_and(|e| e <= attr.len())
                    {
                        data_size = Some(u64::from(val_len));
                    }
                } else if let Some(start_vcn) = u64_at(attr, 0x10) {
                    if start_vcn == 0 {
                        if name_len == 0
                            && let Some(real_size) = u64_at(attr, 0x30)
                        {
                            data_size = Some(real_size);
                        }
                        if (name_len == 0 || !is_metafile)
                            && let Some(attr_flags) = u16_at(attr, 0x0C)
                            && let Some(runs_off) = u16_at(attr, 0x20)
                        {
                            let alloc = if (attr_flags & ATTR_FLAG_COMPRESSED_OR_SPARSE) != 0
                                && runs_off >= 0x48
                            {
                                u64_at(attr, 0x40)
                            } else {
                                u64_at(attr, 0x28)
                            };
                            if let Some(a) = alloc {
                                allocated = allocated.saturating_add(a);
                            }
                        }
                    } else if name_len == 0
                        && is_rec0_ext
                        && let Some(runs_off) = u16_at(attr, 0x20).map(usize::from)
                        && let Some(runs_slice) = attr.get(runs_off..)
                        && let Some(runs) = decode_run_list(runs_slice)
                    {
                        mft_runs.push((start_vcn, runs));
                    }
                }
            }
            ATTR_REPARSE_POINT => {
                is_reparse = true;
                if non_resident == 0
                    && let Some(val) = resident_value(attr)
                    && let Some(tag) = u32_at(val, 0)
                {
                    reparse_tag = Some(tag);
                }
            }
            _ => {}
        }
    }

    // A large $REPARSE_POINT is stored outside the record; the tag beside the name still tells links apart.
    if is_reparse {
        reparse_tag = reparse_tag.or(name_reparse_tag);
    }

    if base_ref != 0 {
        return Some(ParsedRecord::Extension(ExtensionRecord {
            base_rec: base_ref & REF_RECORD_MASK,
            base_seq: (base_ref >> 48) as u16,
            name: kept_name,
            size: data_size,
            allocated,
            modified,
            is_reparse,
            reparse_tag,
            mft_runs,
        }));
    }

    let mut entry_flags = ENTRY_IN_USE;
    if is_dir {
        entry_flags |= ENTRY_IS_DIR;
    }
    if is_reparse {
        entry_flags |= ENTRY_IS_REPARSE;
    }
    if let Some(tag) = reparse_tag {
        apply_reparse_tag(&mut entry_flags, tag);
    }
    if data_size.is_some() {
        entry_flags |= ENTRY_HAS_DATA;
    }
    if modified.is_some() {
        entry_flags |= ENTRY_HAS_MTIME;
    }

    let (name, parent_rec, parent_seq) = match kept_name {
        Some(pname) => {
            if pname.is_dos {
                entry_flags |= ENTRY_NAME_IS_DOS;
            }
            (
                Some(pname.name),
                u32::try_from(pname.parent_rec).unwrap_or(NO_REC),
                pname.parent_seq,
            )
        }
        None => (None, NO_REC, 0),
    };

    Some(ParsedRecord::Base(MftEntry {
        name,
        size: data_size.unwrap_or(0),
        allocated,
        modified: modified.unwrap_or(0),
        parent_rec,
        parent_seq,
        seq,
        flags: entry_flags,
    }))
}

fn merge_extensions(entries: &mut [MftEntry], extensions: Vec<ExtensionRecord>) {
    for ext in extensions {
        let Ok(base_idx) = usize::try_from(ext.base_rec) else {
            continue;
        };
        let Some(base) = entries.get_mut(base_idx) else {
            continue;
        };
        if (base.flags & ENTRY_IN_USE) == 0 {
            continue;
        }
        if ext.base_seq != 0 && base.seq != ext.base_seq {
            continue;
        }
        if ext.is_reparse {
            base.flags |= ENTRY_IS_REPARSE;
        }
        if let Some(tag) = ext.reparse_tag {
            apply_reparse_tag(&mut base.flags, tag);
        }
        base.allocated = base.allocated.saturating_add(ext.allocated);
        if let Some(mtime) = ext.modified
            && (base.flags & ENTRY_HAS_MTIME) == 0
        {
            base.modified = mtime;
            base.flags |= ENTRY_HAS_MTIME;
        }
        if let Some(size) = ext.size
            && (base.flags & ENTRY_HAS_DATA) == 0
        {
            base.size = size;
            base.flags |= ENTRY_HAS_DATA;
        }
        if let Some(pname) = ext.name {
            let take =
                base.name.is_none() || ((base.flags & ENTRY_NAME_IS_DOS) != 0 && !pname.is_dos);
            if take {
                base.name = Some(pname.name);
                base.parent_rec = u32::try_from(pname.parent_rec).unwrap_or(NO_REC);
                base.parent_seq = pname.parent_seq;
                if pname.is_dos {
                    base.flags |= ENTRY_NAME_IS_DOS;
                } else {
                    base.flags &= !ENTRY_NAME_IS_DOS;
                }
            }
        }
    }
}

fn build_tree(root_path: PathBuf, entries: &mut [MftEntry]) -> Result<Tree, String> {
    let root_entry = entries
        .get(ROOT_RECORD)
        .filter(|e| (e.flags & ENTRY_IN_USE) != 0 && (e.flags & ENTRY_IS_DIR) != 0)
        .ok_or_else(|| "missing or invalid MFT root record".to_string())?;
    let root_modified = root_entry.modified;
    let root_cloud = root_entry.maybe_cloud();

    let n = entries.len();
    let mut first_child = vec![NO_REC; n];
    let mut next_sibling = vec![NO_REC; n];
    let mut live_estimate = 1usize;

    for (idx, entry) in entries.iter().enumerate() {
        if idx == ROOT_RECORD || (entry.flags & ENTRY_IN_USE) == 0 || entry.name.is_none() {
            continue;
        }
        let parent_idx = entry.parent_rec as usize;
        if idx < METAFILE_LIMIT && parent_idx != ROOT_RECORD {
            continue;
        }
        if parent_idx < METAFILE_LIMIT && parent_idx != ROOT_RECORD {
            continue;
        }
        let Some(parent) = entries.get(parent_idx) else {
            continue;
        };
        if (parent.flags & ENTRY_IN_USE) == 0
            || (parent.flags & ENTRY_IS_DIR) == 0
            || parent.is_link()
            || parent.seq != entry.parent_seq
        {
            continue;
        }
        let Ok(idx_u32) = u32::try_from(idx) else {
            continue;
        };
        next_sibling[idx] = first_child[parent_idx];
        first_child[parent_idx] = idx_u32;
        live_estimate += 1;
    }

    let mut visited = vec![false; n];
    visited[ROOT_RECORD] = true;

    let root_name = root_path.to_string_lossy().into_owned().into_boxed_str();
    let root_spec = NodeSpec {
        name: root_name,
        size: 0,
        allocated: 0,
        modified: root_modified,
        is_dir: true,
        cloud: root_cloud,
    };

    analyze::build_tree_bfs(
        root_path,
        root_spec,
        ROOT_RECORD,
        live_estimate,
        true,
        |parent_rec, out| {
            let mut cur = first_child[parent_rec];
            while cur != NO_REC {
                let idx = cur as usize;
                cur = next_sibling[idx];
                if visited[idx] {
                    continue;
                }
                visited[idx] = true;

                let entry = &mut entries[idx];
                let Some(name) = entry.name.take() else {
                    continue;
                };
                let is_metafile = idx < METAFILE_LIMIT;
                let is_link = entry.is_link();
                let is_dir = !is_metafile && !is_link && (entry.flags & ENTRY_IS_DIR) != 0;
                let size = if is_dir || is_link { 0 } else { entry.size };
                let allocated = if is_dir || is_link {
                    0
                } else {
                    entry.allocated
                };
                let cloud = entry.maybe_cloud();
                out.push((
                    NodeSpec {
                        name,
                        size,
                        allocated,
                        modified: entry.modified,
                        is_dir,
                        cloud,
                    },
                    idx,
                ));
            }
        },
    )
}

fn read_exact_bytes<R: Read>(reader: &mut R, buf: &mut [u8]) -> io::Result<()> {
    let mut pos = 0usize;
    while pos < buf.len() {
        match reader.read(&mut buf[pos..]) {
            Ok(0) => return Err(io::Error::new(io::ErrorKind::UnexpectedEof, "short read")),
            Ok(n) => pos += n,
            Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
            Err(e) => return Err(e),
        }
    }
    Ok(())
}

struct StreamState {
    entries: Vec<MftEntry>,
    extensions: Vec<ExtensionRecord>,
    rec0_seq: u16,
    extents_by_vcn: BTreeMap<u64, Vec<DataRun>>,
    record_idx: usize,
    files: u64,
    dirs: u64,
    bytes: u64,
}

impl StreamState {
    fn ingest_record(&mut self, rec_buf: &mut [u8]) {
        let idx = self.record_idx;
        if idx >= self.entries.len() {
            return;
        }
        self.record_idx += 1;
        match parse_record(rec_buf, idx) {
            Some(ParsedRecord::Base(entry)) => {
                if idx != ROOT_RECORD {
                    let is_meta = idx < METAFILE_LIMIT;
                    let is_link = entry.is_link();
                    let is_dir = !is_meta && !is_link && (entry.flags & ENTRY_IS_DIR) != 0;
                    if is_dir {
                        self.dirs += 1;
                    } else {
                        self.files += 1;
                        if !is_link {
                            self.bytes = self.bytes.saturating_add(entry.size);
                        }
                    }
                }
                if let Some(slot) = self.entries.get_mut(idx) {
                    *slot = entry;
                }
            }
            Some(ParsedRecord::Extension(mut ext)) => {
                if ext.base_rec == 0 && ext.base_seq == self.rec0_seq {
                    for (start_vcn, runs) in ext.mft_runs.drain(..) {
                        self.extents_by_vcn.entry(start_vcn).or_insert(runs);
                    }
                }
                if let Some(sz) = ext.size {
                    self.bytes = self.bytes.saturating_add(sz);
                }
                self.extensions.push(ext);
            }
            None => {}
        }
    }
}

fn read_mft_from_reader<R: Read + Seek>(
    reader: &mut R,
    root_path: PathBuf,
    cancel: &AtomicBool,
    on_progress: &(impl Fn(&ScanProgress) + Sync),
) -> Result<Tree, MftError> {
    if cancel.load(Ordering::Relaxed) {
        return Err(MftError::Cancelled);
    }

    // Read 4096 bytes at offset 0 so the boot-sector read is sector-aligned on both 512B and 4Kn drives.
    let mut boot_buf = [0u8; 4096];
    reader
        .seek(SeekFrom::Start(0))
        .map_err(|_| MftError::Fallback("boot sector read failed"))?;
    read_exact_bytes(reader, &mut boot_buf)
        .map_err(|_| MftError::Fallback("boot sector read failed"))?;
    let boot = BootSector::parse(&boot_buf).ok_or(MftError::Fallback("not NTFS"))?;

    let mft_offset = boot
        .mft_start_lcn
        .checked_mul(boot.cluster_size)
        .ok_or(MftError::Fallback("mft offset overflow"))?;
    let rec0_read_len = boot.record_size.max(boot.bytes_per_sector as usize);
    let mut rec0_buf = vec![0u8; rec0_read_len];
    reader
        .seek(SeekFrom::Start(mft_offset))
        .map_err(|_| MftError::Fallback("record 0 read failed"))?;
    read_exact_bytes(reader, &mut rec0_buf)
        .map_err(|_| MftError::Fallback("record 0 read failed"))?;
    let layout = parse_mft_layout(&mut rec0_buf[..boot.record_size], &boot)
        .ok_or(MftError::Fallback("record 0 layout"))?;

    let mut entries: Vec<MftEntry> = Vec::new();
    entries
        .try_reserve_exact(layout.total_records)
        .map_err(|_| MftError::Fallback("mft entries allocation failed"))?;
    entries.resize_with(layout.total_records, MftEntry::default);

    let align = boot.cluster_size.max(u64::from(boot.bytes_per_sector));
    let chunk_bytes = if align >= TARGET_CHUNK_BYTES {
        align
    } else {
        (TARGET_CHUNK_BYTES / align) * align
    };
    let est_mft_bytes = (layout.total_records as u64)
        .saturating_mul(boot.record_size as u64)
        .div_ceil(align)
        .saturating_mul(align);
    let cap_bytes = if layout.has_attr_list {
        est_mft_bytes.max(align)
    } else {
        layout
            .initial_runs
            .iter()
            .filter(|r| r.lcn.is_some())
            .filter_map(|r| r.clusters.checked_mul(boot.cluster_size))
            .max()
            .unwrap_or(align)
            .max(align)
    };
    let buf_len = usize::try_from(chunk_bytes.min(cap_bytes))
        .map_err(|_| MftError::Fallback("mft chunk buffer size invalid"))?;
    let mut buf = vec![0u8; buf_len];
    let mut carry: Vec<u8> = Vec::new();

    let mut extents_by_vcn = BTreeMap::new();
    extents_by_vcn.insert(0u64, layout.initial_runs);

    let mut state = StreamState {
        entries,
        extensions: Vec::new(),
        rec0_seq: layout.rec0_seq,
        extents_by_vcn,
        record_idx: 0,
        files: 0,
        dirs: 0,
        bytes: 0,
    };

    let start = Instant::now();
    let mut last_ms = 0u64;
    let total_records_u64 = (layout.total_records as u64).max(1);
    let rec_size = boot.record_size;
    let mut next_vcn = 0u64;

    while state.record_idx < layout.total_records {
        let Some(runs) = state.extents_by_vcn.remove(&next_vcn) else {
            return Err(MftError::Fallback("missing $MFT continuation"));
        };

        for run in runs {
            if state.record_idx >= layout.total_records {
                break;
            }
            next_vcn = next_vcn
                .checked_add(run.clusters)
                .ok_or(MftError::Fallback("mft run overflow"))?;
            let run_bytes = run
                .clusters
                .checked_mul(boot.cluster_size)
                .ok_or(MftError::Fallback("mft run overflow"))?;

            let Some(lcn) = run.lcn else {
                // Sparse MFT run: advance record index across zero-filled bytes without reading disk.
                let mut rem = run_bytes;
                if !carry.is_empty() {
                    let need = (rec_size - carry.len()) as u64;
                    if rem < need {
                        carry.resize(carry.len() + rem as usize, 0);
                        continue;
                    }
                    carry.clear();
                    state.record_idx = (state.record_idx + 1).min(layout.total_records);
                    rem -= need;
                }
                let skip_recs = rem / (rec_size as u64);
                let tail = (rem % (rec_size as u64)) as usize;
                let skip_usize = usize::try_from(skip_recs).unwrap_or(layout.total_records);
                state.record_idx = state
                    .record_idx
                    .saturating_add(skip_usize)
                    .min(layout.total_records);
                if tail > 0 {
                    carry.resize(tail, 0);
                }
                continue;
            };

            let offset = lcn
                .checked_mul(boot.cluster_size)
                .ok_or(MftError::Fallback("mft run overflow"))?;
            reader
                .seek(SeekFrom::Start(offset))
                .map_err(|_| MftError::Fallback("mft read failed"))?;

            let mut remaining = run_bytes;
            while remaining > 0 && state.record_idx < layout.total_records {
                if cancel.load(Ordering::Relaxed) {
                    return Err(MftError::Cancelled);
                }
                let to_read = usize::try_from(remaining.min(buf.len() as u64))
                    .map_err(|_| MftError::Fallback("mft read failed"))?;
                let slice = &mut buf[..to_read];
                read_exact_bytes(reader, slice)
                    .map_err(|_| MftError::Fallback("mft read failed"))?;
                remaining -= to_read as u64;

                let mut cursor = 0usize;
                if !carry.is_empty() {
                    let need = rec_size - carry.len();
                    if to_read < need {
                        carry.extend_from_slice(slice);
                        cursor = to_read;
                    } else {
                        carry.extend_from_slice(&slice[..need]);
                        state.ingest_record(&mut carry);
                        carry.clear();
                        cursor = need;
                    }
                }

                let rest = &mut slice[cursor..];
                let full_len = (rest.len() / rec_size) * rec_size;
                for rec in rest[..full_len].chunks_exact_mut(rec_size) {
                    if state.record_idx >= layout.total_records {
                        break;
                    }
                    state.ingest_record(rec);
                }
                if full_len < rest.len() && state.record_idx < layout.total_records {
                    carry.extend_from_slice(&rest[full_len..]);
                }

                let elapsed_ms = u64::try_from(start.elapsed().as_millis()).unwrap_or(u64::MAX);
                if elapsed_ms.saturating_sub(last_ms) >= PROGRESS_INTERVAL_MS {
                    last_ms = elapsed_ms;
                    let pct =
                        ((state.record_idx as u64).saturating_mul(100) / total_records_u64).min(99);
                    on_progress(&ScanProgress {
                        files: state.files,
                        dirs: state.dirs,
                        bytes: state.bytes,
                        current: "Reading NTFS file table".to_string(),
                        percent: pct as u8,
                    });
                }
            }
        }
    }

    if cancel.load(Ordering::Relaxed) {
        return Err(MftError::Cancelled);
    }

    merge_extensions(&mut state.entries, state.extensions);
    build_tree(root_path, &mut state.entries).map_err(|_| MftError::Fallback("root record invalid"))
}

#[cfg(windows)]
fn open_volume(drive: char) -> io::Result<std::fs::File> {
    use std::fs::OpenOptions;
    use std::os::windows::fs::OpenOptionsExt;

    OpenOptions::new()
        .read(true)
        .share_mode(FILE_SHARE_READ_WRITE)
        .open(format!(r"\\.\{drive}:"))
}

/// Attempt to scan an NTFS volume root directly via its `$MFT`.
#[cfg(windows)]
pub(crate) fn scan_volume(
    root: &Path,
    drive: char,
    cancel: &AtomicBool,
    on_progress: &(impl Fn(&ScanProgress) + Sync),
) -> Result<Tree, MftError> {
    if cancel.load(Ordering::Relaxed) {
        return Err(MftError::Cancelled);
    }
    let mut file = open_volume(drive).map_err(|_| MftError::Fallback("open volume failed"))?;
    read_mft_from_reader(&mut file, root.to_path_buf(), cancel, on_progress)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Cursor;

    fn put_u16(buf: &mut [u8], off: usize, val: u16) {
        buf[off..off + 2].copy_from_slice(&val.to_le_bytes());
    }

    fn put_u32(buf: &mut [u8], off: usize, val: u32) {
        buf[off..off + 4].copy_from_slice(&val.to_le_bytes());
    }

    fn put_u64(buf: &mut [u8], off: usize, val: u64) {
        buf[off..off + 8].copy_from_slice(&val.to_le_bytes());
    }

    fn make_ref(rec: u64, seq: u16) -> u64 {
        (rec & REF_RECORD_MASK) | (u64::from(seq) << 48)
    }

    fn build_std_info_attr(mtime_ft: u64, file_attrs: u32) -> Vec<u8> {
        let mut val = vec![0u8; 48];
        put_u64(&mut val, 0x08, mtime_ft);
        put_u32(&mut val, 0x20, file_attrs);
        build_resident_attr(ATTR_STD_INFO, &val)
    }

    fn build_file_name_attr(
        parent_rec: u64,
        parent_seq: u16,
        namespace: u8,
        name: &str,
    ) -> Vec<u8> {
        let utf16: Vec<u16> = name.encode_utf16().collect();
        let mut val = vec![0u8; 0x42 + utf16.len() * 2];
        put_u64(&mut val, 0x00, make_ref(parent_rec, parent_seq));
        val[0x40] = u8::try_from(utf16.len()).expect("short test name");
        val[0x41] = namespace;
        for (i, u) in utf16.iter().enumerate() {
            put_u16(&mut val, 0x42 + i * 2, *u);
        }
        build_resident_attr(ATTR_FILE_NAME, &val)
    }

    fn build_resident_attr(attr_type: u32, val: &[u8]) -> Vec<u8> {
        let total = (24 + val.len()).div_ceil(8) * 8;
        let mut buf = vec![0u8; total];
        put_u32(&mut buf, 0x00, attr_type);
        put_u32(&mut buf, 0x04, total as u32);
        buf[0x08] = 0; // resident
        buf[0x09] = 0; // unnamed
        put_u32(&mut buf, 0x10, val.len() as u32);
        put_u16(&mut buf, 0x14, 24);
        buf[24..24 + val.len()].copy_from_slice(val);
        buf
    }

    fn build_named_resident_data_attr(stream_name: &str, data_len: usize) -> Vec<u8> {
        let name_u16: Vec<u16> = stream_name.encode_utf16().collect();
        let name_bytes = name_u16.len() * 2;
        let val_off = (24 + name_bytes).div_ceil(8) * 8;
        let total = (val_off + data_len).div_ceil(8) * 8;
        let mut buf = vec![0u8; total];
        put_u32(&mut buf, 0x00, ATTR_DATA);
        put_u32(&mut buf, 0x04, total as u32);
        buf[0x08] = 0;
        buf[0x09] = name_u16.len() as u8;
        put_u16(&mut buf, 0x0A, 24);
        put_u32(&mut buf, 0x10, data_len as u32);
        put_u16(&mut buf, 0x14, val_off as u16);
        for (i, u) in name_u16.iter().enumerate() {
            put_u16(&mut buf, 24 + i * 2, *u);
        }
        buf
    }

    fn build_nonresident_attr(
        attr_type: u32,
        start_vcn: u64,
        real_size: u64,
        runs: &[u8],
    ) -> Vec<u8> {
        let runs_off = 0x40usize;
        let total = (runs_off + runs.len()).div_ceil(8) * 8;
        let mut buf = vec![0u8; total];
        put_u32(&mut buf, 0x00, attr_type);
        put_u32(&mut buf, 0x04, total as u32);
        buf[0x08] = 1; // non-resident
        buf[0x09] = 0; // unnamed
        put_u64(&mut buf, 0x10, start_vcn);
        put_u16(&mut buf, 0x20, runs_off as u16);
        put_u64(&mut buf, 0x28, real_size.div_ceil(4096) * 4096);
        put_u64(&mut buf, 0x30, real_size);
        buf[runs_off..runs_off + runs.len()].copy_from_slice(runs);
        buf
    }

    fn build_nonresident_data_attr(start_vcn: u64, real_size: u64, runs: &[u8]) -> Vec<u8> {
        build_nonresident_attr(ATTR_DATA, start_vcn, real_size, runs)
    }

    fn build_nonresident_data_attr_ex(
        stream_name: Option<&str>,
        attr_flags: u16,
        start_vcn: u64,
        allocated_size: u64,
        real_size: u64,
        compressed_size: Option<u64>,
        runs: &[u8],
    ) -> Vec<u8> {
        let name_u16: Vec<u16> = stream_name
            .map(|s| s.encode_utf16().collect())
            .unwrap_or_default();
        let name_off = if compressed_size.is_some() {
            0x48usize
        } else {
            0x40usize
        };
        let runs_off = (name_off + name_u16.len() * 2).div_ceil(8) * 8;
        let total = (runs_off + runs.len()).div_ceil(8) * 8;
        let mut buf = vec![0u8; total];
        put_u32(&mut buf, 0x00, ATTR_DATA);
        put_u32(&mut buf, 0x04, total as u32);
        buf[0x08] = 1; // non-resident
        buf[0x09] = name_u16.len() as u8;
        if !name_u16.is_empty() {
            put_u16(&mut buf, 0x0A, name_off as u16);
        }
        put_u16(&mut buf, 0x0C, attr_flags);
        put_u64(&mut buf, 0x10, start_vcn);
        put_u16(&mut buf, 0x20, runs_off as u16);
        put_u64(&mut buf, 0x28, allocated_size);
        put_u64(&mut buf, 0x30, real_size);
        if let Some(cs) = compressed_size {
            put_u64(&mut buf, 0x40, cs);
        }
        for (i, u) in name_u16.iter().enumerate() {
            put_u16(&mut buf, name_off + i * 2, *u);
        }
        buf[runs_off..runs_off + runs.len()].copy_from_slice(runs);
        buf
    }

    fn build_reparse_payload(tag: u32) -> [u8; 16] {
        let mut payload = [0u8; 16];
        put_u32(&mut payload, 0, tag);
        payload
    }

    fn assemble_records(raw_records: Vec<Option<Vec<u8>>>) -> Tree {
        let mut state = StreamState {
            entries: Vec::new(),
            extensions: Vec::new(),
            rec0_seq: 1,
            extents_by_vcn: BTreeMap::new(),
            record_idx: 0,
            files: 0,
            dirs: 0,
            bytes: 0,
        };
        state
            .entries
            .resize_with(raw_records.len(), MftEntry::default);
        for (idx, maybe_rec) in raw_records.into_iter().enumerate() {
            state.record_idx = idx;
            if let Some(mut buf) = maybe_rec {
                state.ingest_record(&mut buf);
            }
        }
        merge_extensions(&mut state.entries, state.extensions);
        build_tree(PathBuf::from(r"C:\"), &mut state.entries).expect("build tree")
    }

    fn build_mft_record(
        record_num: u32,
        seq: u16,
        flags: u16,
        base_ref: u64,
        usn: u16,
        attrs: &[Vec<u8>],
    ) -> Vec<u8> {
        let mut rec = vec![0u8; 1024];
        rec[0..4].copy_from_slice(b"FILE");
        let usa_off = 0x30usize;
        let usa_count = 3u16; // USN + 2 sectors (1024 bytes)
        put_u16(&mut rec, 0x04, usa_off as u16);
        put_u16(&mut rec, 0x06, usa_count);
        put_u16(&mut rec, 0x10, seq);
        let first_attr = 0x38usize;
        put_u16(&mut rec, 0x14, first_attr as u16);
        put_u16(&mut rec, 0x16, flags);
        put_u64(&mut rec, 0x20, base_ref);
        put_u32(&mut rec, 0x2C, record_num);

        let mut pos = first_attr;
        for a in attrs {
            rec[pos..pos + a.len()].copy_from_slice(a);
            pos += a.len();
        }
        put_u32(&mut rec, pos, ATTR_END);

        // Stamp USA fixups just like NTFS on disk.
        put_u16(&mut rec, usa_off, usn);
        for sector in 1..usize::from(usa_count) {
            let tail = sector * USA_SECTOR_SIZE - 2;
            let orig = [rec[tail], rec[tail + 1]];
            rec[usa_off + sector * 2..usa_off + sector * 2 + 2].copy_from_slice(&orig);
            put_u16(&mut rec, tail, usn);
        }
        rec
    }

    fn build_boot_sector(
        bytes_per_sector: u16,
        sectors_per_cluster: u8,
        mft_lcn: u64,
        clusters_per_record: i8,
    ) -> Vec<u8> {
        let mut buf = vec![0u8; 4096];
        buf[0x03..0x0B].copy_from_slice(b"NTFS    ");
        put_u16(&mut buf, 0x0B, bytes_per_sector);
        buf[0x0D] = sectors_per_cluster;
        put_u64(&mut buf, 0x30, mft_lcn);
        buf[0x40] = clusters_per_record as u8;
        buf
    }

    #[test]
    fn test_volume_root_detection() {
        assert_eq!(volume_root_drive(Path::new(r"C:\")), Some('C'));
        assert_eq!(volume_root_drive(Path::new(r"c:\")), Some('C'));
        assert_eq!(volume_root_drive(Path::new("d:")), Some('D'));
        assert_eq!(volume_root_drive(Path::new("E:/")), Some('E'));
        assert_eq!(volume_root_drive(Path::new(r"\\?\C:\")), Some('C'));
        assert_eq!(volume_root_drive(Path::new(r"\\?\z:")), Some('Z'));

        assert_eq!(volume_root_drive(Path::new(r"C:\Users")), None);
        assert_eq!(volume_root_drive(Path::new(r"\\?\C:\Users")), None);
        assert_eq!(volume_root_drive(Path::new(r"\\?\UNC\srv\share")), None);
        assert_eq!(volume_root_drive(Path::new("/tmp")), None);
        assert_eq!(volume_root_drive(Path::new("")), None);
        assert_eq!(volume_root_drive(Path::new(r"1:\")), None);
    }

    #[test]
    fn test_boot_sector_parsing() {
        let buf = build_boot_sector(512, 8, 786_432, -10);
        let b = BootSector::parse(&buf).expect("valid standard NTFS boot sector");
        assert_eq!(b.bytes_per_sector, 512);
        assert_eq!(b.cluster_size, 4096);
        assert_eq!(b.mft_start_lcn, 786_432);
        assert_eq!(b.record_size, 1024);

        // Large sectors_per_cluster (> 0x80: 0xF8 = -8 => 2^8 = 256 sectors = 128 KiB cluster).
        let big_cluster = build_boot_sector(512, 0xF8, 16, -12);
        let b2 = BootSector::parse(&big_cluster).expect("valid 128 KiB cluster NTFS");
        assert_eq!(b2.cluster_size, 128 * 1024);
        assert_eq!(b2.record_size, 4096);

        // Positive clusters_per_record (1 cluster = 4096 bytes).
        let pos_rec = build_boot_sector(512, 8, 4, 1);
        let b3 = BootSector::parse(&pos_rec).expect("valid positive clusters/record");
        assert_eq!(b3.record_size, 4096);

        // Non-NTFS OEM rejected.
        let mut fat = build_boot_sector(512, 8, 4, -10);
        fat[0x03..0x0B].copy_from_slice(b"EXFAT   ");
        assert!(BootSector::parse(&fat).is_none());
    }

    #[test]
    fn test_fixups_restore_and_reject_mismatch() {
        // Place sentinel bytes at the end of sector 0 (510..512) and sector 1 (1022..1024)
        // inside a synthetic record, then stamp USN fixups and verify restoration.
        let mut raw = vec![0u8; 1024];
        raw[0..4].copy_from_slice(b"FILE");
        put_u16(&mut raw, 0x04, 0x30);
        put_u16(&mut raw, 0x06, 3);
        let usn = 0xABCDu16;
        put_u16(&mut raw, 0x30, usn);
        // Expected restored tail bytes:
        put_u16(&mut raw, 0x32, 0x1122);
        put_u16(&mut raw, 0x34, 0x3344);
        // On-disk sector tails carry USN:
        put_u16(&mut raw, 510, usn);
        put_u16(&mut raw, 1022, usn);

        let mut good = raw.clone();
        assert!(apply_fixups(&mut good));
        assert_eq!(u16_at(&good, 510), Some(0x1122));
        assert_eq!(u16_at(&good, 1022), Some(0x3344));

        // Mismatched USN in second sector must fail without modifying first sector.
        let mut bad = raw;
        put_u16(&mut bad, 1022, 0x9999);
        assert!(!apply_fixups(&mut bad));
        assert_eq!(u16_at(&bad, 510), Some(usn));
    }

    #[test]
    fn test_decode_run_list_multi_negative_and_sparse() {
        // Run 1: len_size=1, off_size=1 => header 0x11, len=10 (0x0A), off=+100 (0x64) -> LCN 100, 10 clusters
        // Run 2: len_size=1, off_size=0 => header 0x01, len=5  (0x05), sparse          -> None,    5 clusters
        // Run 3: len_size=1, off_size=1 => header 0x11, len=8  (0x08), off=-40 (0xD8)  -> LCN 60,  8 clusters
        // Run 4: len_size=2, off_size=2 => header 0x22, len=300 (0x012C), off=+500 (0x01F4) -> LCN 560, 300 clusters
        // Terminator: 0x00
        let encoded = [
            0x11, 0x0A, 0x64, 0x01, 0x05, 0x11, 0x08, 0xD8, 0x22, 0x2C, 0x01, 0xF4, 0x01, 0x00,
        ];
        let runs = decode_run_list(&encoded).expect("decode multi-run list");
        assert_eq!(
            runs,
            vec![
                DataRun {
                    lcn: Some(100),
                    clusters: 10
                },
                DataRun {
                    lcn: None,
                    clusters: 5
                },
                DataRun {
                    lcn: Some(60),
                    clusters: 8
                },
                DataRun {
                    lcn: Some(560),
                    clusters: 300
                },
            ]
        );

        // Negative LCN underflow (< 0) must be rejected.
        let underflow = [0x11, 0x01, 0xFE, 0x00]; // LCN = -2
        assert!(decode_run_list(&underflow).is_none());
    }

    #[test]
    fn test_attribute_parsing_and_filetime() {
        // FILETIME -> Unix ms:
        // 1970-01-01T00:00:00Z = 116_444_736_000_000_000 ticks -> 0 ms.
        assert_eq!(filetime_to_unix_ms(116_444_736_000_000_000), 0);
        // 2023-11-14T22:13:20Z = 1_700_000_000_000 ms after Unix epoch.
        assert_eq!(
            filetime_to_unix_ms(116_444_736_000_000_000 + 1_700_000_000_000 * 10_000),
            1_700_000_000_000
        );
        // Pre-1970: 1969-12-31T23:59:59Z -> -1000 ms.
        assert_eq!(
            filetime_to_unix_ms(116_444_736_000_000_000 - 1_000 * 10_000),
            -1_000
        );
        assert_eq!(filetime_to_unix_ms(0), 0);

        // Record with:
        // - $STANDARD_INFORMATION mtime = 1_700_000_000_000 ms
        // - DOS $FILE_NAME ("LONGFI~1.TXT") followed by Win32 $FILE_NAME ("LongFileName.txt")
        // - Resident unnamed $DATA (42 bytes)
        // - Named $DATA stream "Zone.Identifier" (128 bytes) -> MUST be ignored
        let ft = 116_444_736_000_000_000 + 1_700_000_000_000 * 10_000;
        let mut rec = build_mft_record(
            20,
            1,
            MFT_FLAG_IN_USE,
            0,
            0x0001,
            &[
                build_std_info_attr(ft, 0x20),
                build_file_name_attr(5, 5, NS_DOS, "LONGFI~1.TXT"),
                build_file_name_attr(5, 5, 1, "LongFileName.txt"),
                build_resident_attr(ATTR_DATA, &[0xAB; 42]),
                build_named_resident_data_attr("Zone.Identifier", 128),
            ],
        );
        let Some(ParsedRecord::Base(entry)) = parse_record(&mut rec, 20) else {
            panic!("expected base record");
        };
        assert_eq!(entry.name.as_deref(), Some("LongFileName.txt"));
        assert_eq!(entry.size, 42);
        assert_eq!(entry.modified, 1_700_000_000_000);
        assert_eq!(entry.flags & ENTRY_IS_REPARSE, 0);

        // Win32 before DOS keeps Win32; non-resident $DATA takes start_vcn == 0 real_size and ignores start_vcn > 0.
        let mut rec2 = build_mft_record(
            21,
            2,
            MFT_FLAG_IN_USE,
            0,
            0x0002,
            &[
                build_file_name_attr(5, 5, 1, "big.bin"),
                build_file_name_attr(5, 5, NS_DOS, "BIG~1.BIN"),
                build_nonresident_data_attr(0, 987_654_321, &[0x11, 0x10, 0x20, 0x00]),
                build_nonresident_data_attr(16, 111_111, &[0x11, 0x10, 0x40, 0x00]),
            ],
        );
        let Some(ParsedRecord::Base(entry2)) = parse_record(&mut rec2, 21) else {
            panic!("expected base record 2");
        };
        assert_eq!(entry2.name.as_deref(), Some("big.bin"));
        assert_eq!(entry2.size, 987_654_321);
    }

    #[test]
    fn test_tree_assembly_synthetic_records() {
        let mtime_base = 116_444_736_000_000_000 + 1_700_000_000_000 * 10_000;
        let mtime_newer = 116_444_736_000_000_000 + 1_700_000_005_000 * 10_000;

        let mut raw_records: Vec<Option<Vec<u8>>> = vec![None; 35];

        // Record 0: $MFT metafile under root 5 (size 4096).
        raw_records[0] = Some(build_mft_record(
            0,
            1,
            MFT_FLAG_IN_USE,
            0,
            1,
            &[
                build_std_info_attr(mtime_base, 0),
                build_file_name_attr(5, 5, 3, "$MFT"),
                build_nonresident_data_attr(0, 4096, &[0x11, 0x01, 0x04, 0x00]),
            ],
        ));

        // Record 5: Root directory "." (self-parented to 5, seq 5).
        raw_records[5] = Some(build_mft_record(
            5,
            5,
            MFT_FLAG_IN_USE | MFT_FLAG_DIR,
            0,
            1,
            &[
                build_std_info_attr(mtime_base, 0),
                build_file_name_attr(5, 5, 3, "."),
            ],
        ));

        // Record 16: Directory "docs" under root 5 (seq 1).
        raw_records[16] = Some(build_mft_record(
            16,
            1,
            MFT_FLAG_IN_USE | MFT_FLAG_DIR,
            0,
            1,
            &[
                build_std_info_attr(mtime_base, 0),
                build_file_name_attr(5, 5, 1, "docs"),
            ],
        ));

        // Record 17: Nested dir "sub" under "docs" (16, seq 1).
        raw_records[17] = Some(build_mft_record(
            17,
            2,
            MFT_FLAG_IN_USE | MFT_FLAG_DIR,
            0,
            1,
            &[
                build_std_info_attr(mtime_base, 0),
                build_file_name_attr(16, 1, 1, "sub"),
            ],
        ));

        // Record 18: Hard-linked file with TWO Win32 $FILE_NAMEs (one under 16 "docs", one under 17 "sub").
        // Must be counted ONCE under its first non-DOS parent ("docs/linked.txt", 300 bytes).
        raw_records[18] = Some(build_mft_record(
            18,
            1,
            MFT_FLAG_IN_USE,
            0,
            1,
            &[
                build_std_info_attr(mtime_newer, 0),
                build_file_name_attr(16, 1, 1, "linked.txt"),
                build_file_name_attr(17, 2, 1, "linked_alias.txt"),
                build_resident_attr(ATTR_DATA, &[1u8; 300]),
            ],
        ));

        // Record 19: Extension record appearing BEFORE its base record (20), supplying $DATA (5000 bytes).
        raw_records[19] = Some(build_mft_record(
            19,
            1,
            MFT_FLAG_IN_USE,
            make_ref(20, 3),
            1,
            &[build_nonresident_data_attr(
                0,
                5000,
                &[0x11, 0x02, 0x10, 0x00],
            )],
        ));

        // Record 20: Base file "extfile.log" under "sub" (17, seq 2) whose $DATA lives in extension record 19.
        raw_records[20] = Some(build_mft_record(
            20,
            3,
            MFT_FLAG_IN_USE,
            0,
            1,
            &[
                build_std_info_attr(mtime_base, 0),
                build_file_name_attr(17, 2, 1, "extfile.log"),
            ],
        ));

        // Record 21: Orphan file (parent seq mismatch: points to dir 16 with wrong seq 99 != 1).
        raw_records[21] = Some(build_mft_record(
            21,
            1,
            MFT_FLAG_IN_USE,
            0,
            1,
            &[
                build_std_info_attr(mtime_base, 0),
                build_file_name_attr(16, 99, 1, "orphan.dat"),
                build_nonresident_data_attr(0, 777, &[0x11, 0x01, 0x20, 0x00]),
            ],
        ));

        // Record 22: Reparse directory "junction" under root 5 (has 0x400 in $STANDARD_INFORMATION + $REPARSE_POINT).
        // Must appear as a 0-byte leaf file.
        let mut junc_reparse = [0u8; 16];
        put_u32(&mut junc_reparse, 0, 0xA000_0003);
        raw_records[22] = Some(build_mft_record(
            22,
            1,
            MFT_FLAG_IN_USE | MFT_FLAG_DIR,
            0,
            1,
            &[
                build_std_info_attr(mtime_base, FILE_ATTR_REPARSE_POINT),
                build_file_name_attr(5, 5, 1, "junction"),
                build_resident_attr(ATTR_REPARSE_POINT, &junc_reparse),
            ],
        ));

        // Record 23: Child inside reparse dir 22 -> MUST be dropped!
        raw_records[23] = Some(build_mft_record(
            23,
            1,
            MFT_FLAG_IN_USE,
            0,
            1,
            &[
                build_std_info_attr(mtime_base, 0),
                build_file_name_attr(22, 1, 1, "hidden_under_reparse.bin"),
                build_nonresident_data_attr(0, 999, &[0x11, 0x01, 0x21, 0x00]),
            ],
        ));

        // Records 24 & 25: Parent cycle (24 -> 25 -> 24) and record 26 self-cycle (26 -> 26). Must not hang.
        raw_records[24] = Some(build_mft_record(
            24,
            1,
            MFT_FLAG_IN_USE | MFT_FLAG_DIR,
            0,
            1,
            &[build_file_name_attr(25, 1, 1, "cycle_a")],
        ));
        raw_records[25] = Some(build_mft_record(
            25,
            1,
            MFT_FLAG_IN_USE | MFT_FLAG_DIR,
            0,
            1,
            &[build_file_name_attr(24, 1, 1, "cycle_b")],
        ));
        raw_records[26] = Some(build_mft_record(
            26,
            1,
            MFT_FLAG_IN_USE | MFT_FLAG_DIR,
            0,
            1,
            &[build_file_name_attr(26, 1, 1, "self_cycle")],
        ));

        let mut state = StreamState {
            entries: Vec::new(),
            extensions: Vec::new(),
            rec0_seq: 1,
            extents_by_vcn: BTreeMap::new(),
            record_idx: 0,
            files: 0,
            dirs: 0,
            bytes: 0,
        };
        state
            .entries
            .resize_with(raw_records.len(), MftEntry::default);

        for (idx, maybe_rec) in raw_records.into_iter().enumerate() {
            state.record_idx = idx;
            if let Some(mut buf) = maybe_rec {
                state.ingest_record(&mut buf);
            }
        }
        merge_extensions(&mut state.entries, state.extensions);

        let tree = build_tree(PathBuf::from(r"C:\"), &mut state.entries).expect("build tree");
        assert!(tree.used_mft());

        let root = tree.view(tree.root()).expect("root view");
        // Expected files: $MFT (4096), docs/linked.txt (300), docs/sub/extfile.log (5000), junction (0) = 4 files.
        // Expected dirs: docs, docs/sub = 2 dirs.
        // Expected total size: 4096 + 300 + 5000 = 9396 bytes.
        assert_eq!(root.name, r"C:\");
        assert!(root.is_dir);
        assert_eq!(root.size, 9396);
        assert_eq!(root.files, 4);
        assert_eq!(root.dirs, 2);
        assert_eq!(root.modified, 1_700_000_005_000);

        let top = tree.children(tree.root());
        let top_names: Vec<&str> = top.iter().map(|n| n.name.as_str()).collect();
        assert_eq!(top_names, vec!["docs", "$MFT", "junction"]);
        assert_eq!(top[0].size, 5300);
        assert_eq!(top[0].files, 2);
        assert_eq!(top[0].dirs, 1);

        let junc = &top[2];
        assert!(!junc.is_dir);
        assert_eq!(junc.size, 0);
        assert_eq!(junc.files, 1);
        assert!(!junc.has_children);

        // Verify largest_files and extensions work identically to walked Tree.
        let largest = tree.largest_files(tree.root(), 10, None);
        let largest_names: Vec<(&str, u64)> = largest
            .iter()
            .map(|f| (f.node.name.as_str(), f.node.size))
            .collect();
        assert_eq!(
            largest_names,
            vec![
                ("extfile.log", 5000),
                ("$MFT", 4096),
                ("linked.txt", 300),
                ("junction", 0),
            ]
        );
        assert!(
            tree.search(tree.root(), "orphan", 10, 0)
                .unwrap()
                .is_empty()
        );
        assert!(
            tree.search(tree.root(), "hidden", 10, 0)
                .unwrap()
                .is_empty()
        );
        assert!(tree.search(tree.root(), "cycle", 10, 0).unwrap().is_empty());
    }

    #[test]
    fn test_reparse_cloud_and_extension_tags() {
        let mut raw_records: Vec<Option<Vec<u8>>> = vec![None; 35];
        let run = [0x11, 0x01, 0x10, 0x00];

        raw_records[5] = Some(build_mft_record(
            5,
            5,
            MFT_FLAG_IN_USE | MFT_FLAG_DIR,
            0,
            1,
            &[build_file_name_attr(5, 5, 3, ".")],
        ));

        // Plain ancestor "users" under root 5.
        raw_records[16] = Some(build_mft_record(
            16,
            1,
            MFT_FLAG_IN_USE | MFT_FLAG_DIR,
            0,
            1,
            &[build_file_name_attr(5, 5, 1, "users")],
        ));

        // Cloud directory "OneDrive" (tag 0x9000_701A) under "users".
        let cloud_payload = build_reparse_payload(0x9000_701A);
        raw_records[17] = Some(build_mft_record(
            17,
            1,
            MFT_FLAG_IN_USE | MFT_FLAG_DIR,
            0,
            1,
            &[
                build_std_info_attr(0, FILE_ATTR_REPARSE_POINT),
                build_file_name_attr(16, 1, 1, "OneDrive"),
                build_resident_attr(ATTR_REPARSE_POINT, &cloud_payload),
            ],
        ));

        // Child inside "OneDrive" (inherits cloud downward).
        raw_records[18] = Some(build_mft_record(
            18,
            1,
            MFT_FLAG_IN_USE,
            0,
            1,
            &[
                build_file_name_attr(17, 1, 1, "cloud_doc.docx"),
                build_nonresident_data_attr_ex(None, 0, 0, 4096, 2000, None, &run),
            ],
        ));

        // Plain sibling directory under "users" -> must NOT get cloud flag.
        raw_records[19] = Some(build_mft_record(
            19,
            1,
            MFT_FLAG_IN_USE | MFT_FLAG_DIR,
            0,
            1,
            &[build_file_name_attr(16, 1, 1, "plain_sibling")],
        ));
        raw_records[20] = Some(build_mft_record(
            20,
            1,
            MFT_FLAG_IN_USE,
            0,
            1,
            &[
                build_file_name_attr(19, 1, 1, "local.txt"),
                build_resident_attr(ATTR_DATA, &[1u8; 100]),
            ],
        ));

        // Reparse flag in $STANDARD_INFORMATION with NO $REPARSE_POINT attribute -> link.
        raw_records[21] = Some(build_mft_record(
            21,
            1,
            MFT_FLAG_IN_USE | MFT_FLAG_DIR,
            0,
            1,
            &[
                build_std_info_attr(0, FILE_ATTR_REPARSE_POINT),
                build_file_name_attr(5, 5, 1, "reparse_no_tag"),
            ],
        ));
        raw_records[22] = Some(build_mft_record(
            22,
            1,
            MFT_FLAG_IN_USE,
            0,
            1,
            &[
                build_file_name_attr(21, 1, 1, "dropped_no_tag.bin"),
                build_nonresident_data_attr_ex(None, 0, 0, 8192, 5000, None, &run),
            ],
        ));

        // Non-resident $REPARSE_POINT (tag unreadable) -> conservative link.
        raw_records[23] = Some(build_mft_record(
            23,
            1,
            MFT_FLAG_IN_USE | MFT_FLAG_DIR,
            0,
            1,
            &[
                build_std_info_attr(0, FILE_ATTR_REPARSE_POINT),
                build_file_name_attr(5, 5, 1, "reparse_nonres"),
                build_nonresident_attr(ATTR_REPARSE_POINT, 0, 16, &run),
            ],
        ));
        raw_records[24] = Some(build_mft_record(
            24,
            1,
            MFT_FLAG_IN_USE,
            0,
            1,
            &[
                build_file_name_attr(23, 1, 1, "dropped_nonres.bin"),
                build_nonresident_data_attr_ex(None, 0, 0, 4096, 1000, None, &run),
            ],
        ));

        // Non-resident $REPARSE_POINT, but the tag beside the name says cloud -> real folder.
        let mut tagged_name = build_file_name_attr(5, 5, 1, "nonres_cloud");
        put_u32(&mut tagged_name, 24 + 0x38, FILE_ATTR_REPARSE_POINT);
        put_u32(&mut tagged_name, 24 + 0x3C, 0x9000_701A);
        raw_records[31] = Some(build_mft_record(
            31,
            1,
            MFT_FLAG_IN_USE | MFT_FLAG_DIR,
            0,
            1,
            &[
                build_std_info_attr(0, FILE_ATTR_REPARSE_POINT),
                tagged_name,
                build_nonresident_attr(ATTR_REPARSE_POINT, 0, 16, &run),
            ],
        ));
        raw_records[32] = Some(build_mft_record(
            32,
            1,
            MFT_FLAG_IN_USE,
            0,
            1,
            &[
                build_file_name_attr(31, 1, 1, "kept_nonres.bin"),
                build_nonresident_data_attr_ex(None, 0, 0, 4096, 1000, None, &run),
            ],
        ));

        // Cloud tag stored in an extension record.
        raw_records[25] = Some(build_mft_record(
            25,
            2,
            MFT_FLAG_IN_USE | MFT_FLAG_DIR,
            0,
            1,
            &[
                build_std_info_attr(0, FILE_ATTR_REPARSE_POINT),
                build_file_name_attr(5, 5, 1, "ext_cloud"),
            ],
        ));
        raw_records[26] = Some(build_mft_record(
            26,
            1,
            MFT_FLAG_IN_USE,
            make_ref(25, 2),
            1,
            &[build_resident_attr(ATTR_REPARSE_POINT, &cloud_payload)],
        ));
        raw_records[27] = Some(build_mft_record(
            27,
            1,
            MFT_FLAG_IN_USE,
            0,
            1,
            &[
                build_file_name_attr(25, 2, 1, "in_ext_cloud.txt"),
                build_nonresident_data_attr_ex(None, 0, 0, 4096, 1500, None, &run),
            ],
        ));

        // Junction tag stored in an extension record -> treated as link, child dropped.
        let junc_payload = build_reparse_payload(0xA000_0003);
        raw_records[28] = Some(build_mft_record(
            28,
            1,
            MFT_FLAG_IN_USE | MFT_FLAG_DIR,
            0,
            1,
            &[
                build_std_info_attr(0, FILE_ATTR_REPARSE_POINT),
                build_file_name_attr(5, 5, 1, "ext_junc"),
            ],
        ));
        raw_records[29] = Some(build_mft_record(
            29,
            1,
            MFT_FLAG_IN_USE,
            make_ref(28, 1),
            1,
            &[build_resident_attr(ATTR_REPARSE_POINT, &junc_payload)],
        ));
        raw_records[30] = Some(build_mft_record(
            30,
            1,
            MFT_FLAG_IN_USE,
            0,
            1,
            &[
                build_file_name_attr(28, 1, 1, "dropped_ext_junc.bin"),
                build_nonresident_data_attr_ex(None, 0, 0, 4096, 900, None, &run),
            ],
        ));

        let tree = assemble_records(raw_records);
        let root = tree.view(tree.root()).expect("root");
        assert!(root.cloud);

        let find_one = |name: &str| {
            let hits: Vec<_> = tree
                .search(tree.root(), name, 10, 0)
                .unwrap()
                .into_iter()
                .filter(|h| h.node.name == name)
                .collect();
            assert_eq!(hits.len(), 1, "expected exactly 1 match for {name}");
            hits[0].node.clone()
        };

        let users = find_one("users");
        assert!(users.is_dir);
        assert!(users.cloud);

        let onedrive = find_one("OneDrive");
        assert!(onedrive.is_dir);
        assert!(onedrive.cloud);
        assert_eq!(onedrive.size, 2000);
        assert_eq!(onedrive.allocated, 4096);

        let cloud_doc = find_one("cloud_doc.docx");
        assert!(!cloud_doc.is_dir);
        assert!(cloud_doc.cloud);
        assert_eq!(cloud_doc.size, 2000);
        assert_eq!(cloud_doc.allocated, 4096);

        let plain_sibling = find_one("plain_sibling");
        assert!(plain_sibling.is_dir);
        assert!(!plain_sibling.cloud);
        let local_txt = find_one("local.txt");
        assert!(!local_txt.cloud);

        let no_tag = find_one("reparse_no_tag");
        assert!(!no_tag.is_dir);
        assert_eq!(no_tag.size, 0);
        assert_eq!(no_tag.allocated, 0);
        assert!(no_tag.cloud, "an unidentified reparse point must warn");
        assert!(
            tree.search(tree.root(), "dropped_no_tag", 5, 0)
                .unwrap()
                .is_empty()
        );

        let nonres = find_one("reparse_nonres");
        assert!(!nonres.is_dir);
        assert_eq!(nonres.size, 0);
        assert_eq!(nonres.allocated, 0);
        assert!(
            tree.search(tree.root(), "dropped_nonres", 5, 0)
                .unwrap()
                .is_empty()
        );

        let nonres_cloud = find_one("nonres_cloud");
        assert!(nonres_cloud.is_dir && nonres_cloud.cloud);
        assert_eq!(nonres_cloud.allocated, 4096);
        assert!(find_one("kept_nonres.bin").cloud);

        let ext_cloud = find_one("ext_cloud");
        assert!(ext_cloud.is_dir);
        assert!(ext_cloud.cloud);
        assert_eq!(ext_cloud.size, 1500);
        assert_eq!(ext_cloud.allocated, 4096);
        let in_ext_cloud = find_one("in_ext_cloud.txt");
        assert!(in_ext_cloud.cloud);

        let ext_junc = find_one("ext_junc");
        assert!(!ext_junc.is_dir);
        assert_eq!(ext_junc.size, 0);
        assert_eq!(ext_junc.allocated, 0);
        assert!(
            tree.search(tree.root(), "dropped_ext_junc", 5, 0)
                .unwrap()
                .is_empty()
        );
    }

    #[test]
    fn test_allocated_streams_sparse_extensions_and_badclus() {
        let mut raw_records: Vec<Option<Vec<u8>>> = vec![None; 32];
        let run = [0x11, 0x01, 0x10, 0x00];

        raw_records[5] = Some(build_mft_record(
            5,
            5,
            MFT_FLAG_IN_USE | MFT_FLAG_DIR,
            0,
            1,
            &[build_file_name_attr(5, 5, 3, ".")],
        ));

        // Metafile record 8 ($BadClus): unnamed stream counted, named "$Bad" stream ignored.
        raw_records[8] = Some(build_mft_record(
            8,
            1,
            MFT_FLAG_IN_USE,
            0,
            1,
            &[
                build_file_name_attr(5, 5, 3, "$BadClus"),
                build_nonresident_data_attr_ex(None, 0, 0, 4096, 4096, None, &run),
                build_nonresident_data_attr_ex(
                    Some("$Bad"),
                    0,
                    0,
                    1_000_000_000_000,
                    1_000_000_000_000,
                    None,
                    &run,
                ),
            ],
        ));
        // Extension record of metafile 8: named stream MUST also be ignored (decided by base_rec).
        raw_records[30] = Some(build_mft_record(
            30,
            1,
            MFT_FLAG_IN_USE,
            make_ref(8, 1),
            1,
            &[build_nonresident_data_attr_ex(
                Some("$BadExt"),
                0,
                0,
                500_000_000_000,
                500_000_000_000,
                None,
                &run,
            )],
        ));

        // Plain non-resident file: allocated from 0x28.
        raw_records[16] = Some(build_mft_record(
            16,
            1,
            MFT_FLAG_IN_USE,
            0,
            1,
            &[
                build_file_name_attr(5, 5, 1, "plain.bin"),
                build_nonresident_data_attr_ex(None, 0, 0, 8192, 5000, None, &run),
            ],
        ));

        // Sparse non-resident file: flags 0x8000, runs_off >= 0x48 -> allocated from 0x40.
        raw_records[17] = Some(build_mft_record(
            17,
            1,
            MFT_FLAG_IN_USE,
            0,
            1,
            &[
                build_file_name_attr(5, 5, 1, "sparse.bin"),
                build_nonresident_data_attr_ex(None, 0x8000, 0, 65_536, 65_536, Some(4096), &run),
            ],
        ));

        // Resident file: allocated == 0.
        raw_records[18] = Some(build_mft_record(
            18,
            1,
            MFT_FLAG_IN_USE,
            0,
            1,
            &[
                build_file_name_attr(5, 5, 1, "resident.txt"),
                build_resident_attr(ATTR_DATA, &[0x42; 250]),
            ],
        ));

        // WOF-compressed file: non-link reparse tag 0x8000_0017, sparse 0-alloc unnamed stream
        // + non-resident named stream "WofCompressedData".
        let wof_payload = build_reparse_payload(0x8000_0017);
        raw_records[19] = Some(build_mft_record(
            19,
            1,
            MFT_FLAG_IN_USE,
            0,
            1,
            &[
                build_std_info_attr(0, FILE_ATTR_REPARSE_POINT),
                build_file_name_attr(5, 5, 1, "wof.exe"),
                build_resident_attr(ATTR_REPARSE_POINT, &wof_payload),
                build_nonresident_data_attr_ex(None, 0x8000, 0, 100_000, 100_000, Some(0), &run),
                build_nonresident_data_attr_ex(
                    Some("WofCompressedData"),
                    0,
                    0,
                    24_576,
                    22_000,
                    None,
                    &run,
                ),
            ],
        ));

        // Extension-record data: base has unnamed stream (alloc 4096), extension has named stream (alloc 12288)
        // plus a start_vcn > 0 continuation that must not be double-counted.
        raw_records[20] = Some(build_mft_record(
            20,
            2,
            MFT_FLAG_IN_USE,
            0,
            1,
            &[
                build_file_name_attr(5, 5, 1, "ext_data.dat"),
                build_nonresident_data_attr_ex(None, 0, 0, 4096, 3000, None, &run),
            ],
        ));
        raw_records[21] = Some(build_mft_record(
            21,
            1,
            MFT_FLAG_IN_USE,
            make_ref(20, 2),
            1,
            &[
                build_nonresident_data_attr_ex(
                    Some("ExtraStream"),
                    0,
                    0,
                    12_288,
                    10_000,
                    None,
                    &run,
                ),
                build_nonresident_data_attr_ex(None, 0, 1, 999_999, 999_999, None, &run),
            ],
        ));

        let tree = assemble_records(raw_records);
        let by_name = |name: &str| {
            tree.children(tree.root())
                .into_iter()
                .find(|n| n.name == name)
                .unwrap_or_else(|| panic!("missing {name}"))
        };

        let badclus = by_name("$BadClus");
        assert_eq!(badclus.size, 4096);
        assert_eq!(badclus.allocated, 4096);

        let plain = by_name("plain.bin");
        assert_eq!(plain.size, 5000);
        assert_eq!(plain.allocated, 8192);

        let sparse = by_name("sparse.bin");
        assert_eq!(sparse.size, 65_536);
        assert_eq!(sparse.allocated, 4096);

        let resident = by_name("resident.txt");
        assert_eq!(resident.size, 250);
        assert_eq!(resident.allocated, 0);

        let wof = by_name("wof.exe");
        assert_eq!(wof.size, 100_000);
        assert_eq!(wof.allocated, 24_576);
        assert!(!wof.cloud);

        let ext_data = by_name("ext_data.dat");
        assert_eq!(ext_data.size, 3000);
        assert_eq!(ext_data.allocated, 4096 + 12_288);

        let root = tree.view(tree.root()).expect("root");
        assert_eq!(root.size, 4096 + 5000 + 65_536 + 250 + 100_000 + 3000);
        assert_eq!(root.allocated, 4096 + 8192 + 4096 + 24_576 + 16_384);
        assert!(!root.cloud);
    }

    #[test]
    fn test_corrupted_and_truncated_records_never_panic() {
        let ft = 116_444_736_000_000_000 + 1_700_000_000_000 * 10_000;
        let valid = build_mft_record(
            42,
            7,
            MFT_FLAG_IN_USE,
            0,
            0x1234,
            &[
                build_std_info_attr(ft, 0),
                build_file_name_attr(5, 5, 1, "normal.rs"),
                build_resident_attr(ATTR_DATA, &[0x55; 64]),
            ],
        );

        // Every prefix truncation 0..=len must never panic.
        for len in 0..=valid.len() {
            let mut slice = valid[..len].to_vec();
            let _ = parse_record(&mut slice, 42);
        }

        // Corrupt header fields (huge offsets/lengths, zero attr_len) must never panic.
        let corrupt_cases: [fn(&mut [u8]); 6] = [
            |b| put_u16(b, 0x04, u16::MAX),     // usa_off OOB
            |b| put_u16(b, 0x06, u16::MAX),     // usa_count huge
            |b| put_u16(b, 0x14, u16::MAX),     // first_attr OOB
            |b| put_u32(b, 0x38 + 4, 0),        // zero attr_len (infinite loop guard)
            |b| put_u32(b, 0x38 + 4, u32::MAX), // huge attr_len
            |b| {
                // Corrupt $FILE_NAME length to 255 past attr end
                b.fill(0xFF);
                b[0..4].copy_from_slice(b"FILE");
                put_u16(b, 0x04, 0x30);
                put_u16(b, 0x06, 3);
                put_u16(b, 0x14, 0x38);
                put_u16(b, 0x16, MFT_FLAG_IN_USE);
                put_u16(b, 0x30, 0xFFFF);
            },
        ];
        for mutate in corrupt_cases {
            let mut buf = valid.clone();
            mutate(&mut buf);
            let _ = parse_record(&mut buf, 42);
        }
    }

    #[test]
    fn test_read_mft_from_synthetic_volume_and_cancel() {
        // Build an 8-cluster (32 KiB) NTFS volume image:
        // - Cluster 0 (0x0000): boot sector (512B/sec, 8 sec/cluster = 4096B cluster, MFT at LCN 2, 1024B records)
        // - Cluster 2..4 (0x2000..0x4000): 8 MFT records (8192 bytes)
        let cluster_size = 4096usize;
        let mft_lcn = 2u64;
        let mut img = vec![0u8; 8 * cluster_size];

        let boot = build_boot_sector(512, 8, mft_lcn, -10);
        img[0..boot.len()].copy_from_slice(&boot);

        let mft_base = (mft_lcn as usize) * cluster_size;
        // Record 0 ($MFT): non-resident $DATA with 2 clusters starting at LCN 2 => real_size = 8 * 1024 = 8192.
        let rec0 = build_mft_record(
            0,
            1,
            MFT_FLAG_IN_USE,
            0,
            1,
            &[
                build_file_name_attr(5, 5, 3, "$MFT"),
                build_nonresident_data_attr(0, 8192, &[0x11, 0x02, 0x02, 0x00]),
            ],
        );
        // Record 5 (root dir).
        let rec5 = build_mft_record(
            5,
            5,
            MFT_FLAG_IN_USE | MFT_FLAG_DIR,
            0,
            1,
            &[build_file_name_attr(5, 5, 3, ".")],
        );
        // Record 6 ($Bitmap metafile, 256 bytes).
        let rec6 = build_mft_record(
            6,
            1,
            MFT_FLAG_IN_USE,
            0,
            1,
            &[
                build_file_name_attr(5, 5, 3, "$Bitmap"),
                build_resident_attr(ATTR_DATA, &[0u8; 256]),
            ],
        );

        img[mft_base..mft_base + 1024].copy_from_slice(&rec0);
        img[mft_base + 5 * 1024..mft_base + 6 * 1024].copy_from_slice(&rec5);
        img[mft_base + 6 * 1024..mft_base + 7 * 1024].copy_from_slice(&rec6);

        let cancel = AtomicBool::new(false);
        let mut cursor = Cursor::new(img.clone());
        let tree = read_mft_from_reader(&mut cursor, PathBuf::from(r"C:\"), &cancel, &|_| {})
            .expect("read synthetic MFT volume");
        assert!(tree.used_mft());
        let root = tree.view(tree.root()).expect("root");
        assert_eq!(root.files, 2); // $MFT (8192) + $Bitmap (256)
        assert_eq!(root.size, 8192 + 256);

        // Cancelled must return MftError::Cancelled (never Fallback).
        let cancelled = AtomicBool::new(true);
        let mut cursor2 = Cursor::new(img);
        assert_eq!(
            read_mft_from_reader(&mut cursor2, PathBuf::from(r"C:\"), &cancelled, &|_| {})
                .unwrap_err(),
            MftError::Cancelled
        );

        // Record 0 with a resident or non-resident $ATTRIBUTE_LIST and partial VCN-0 runs is accepted.
        let boot_parsed = BootSector::parse(&boot).expect("boot");
        let mut rec0_res_al = build_mft_record(
            0,
            1,
            MFT_FLAG_IN_USE,
            0,
            1,
            &[
                build_resident_attr(ATTR_ATTR_LIST, &[0u8; 32]),
                build_nonresident_data_attr(0, 32 * 1024, &[0x11, 0x02, 0x02, 0x00]),
            ],
        );
        let layout_res = parse_mft_layout(&mut rec0_res_al, &boot_parsed)
            .expect("resident $ATTRIBUTE_LIST accepted");
        assert!(layout_res.has_attr_list);
        assert_eq!(layout_res.total_records, 32);

        let mut rec0_nonres_al = build_mft_record(
            0,
            1,
            MFT_FLAG_IN_USE,
            0,
            1,
            &[
                build_nonresident_attr(ATTR_ATTR_LIST, 0, 4096, &[0x11, 0x01, 0x09, 0x00]),
                build_nonresident_data_attr(0, 32 * 1024, &[0x11, 0x02, 0x02, 0x00]),
            ],
        );
        let layout_nonres = parse_mft_layout(&mut rec0_nonres_al, &boot_parsed)
            .expect("non-resident $ATTRIBUTE_LIST accepted");
        assert!(layout_nonres.has_attr_list);
        assert_eq!(layout_nonres.total_records, 32);

        // Without $ATTRIBUTE_LIST, real_size exceeding VCN-0 runs must still be rejected.
        let mut rec0_truncated = build_mft_record(
            0,
            1,
            MFT_FLAG_IN_USE,
            0,
            1,
            &[build_nonresident_data_attr(
                0,
                32 * 1024,
                &[0x11, 0x02, 0x02, 0x00],
            )],
        );
        assert!(parse_mft_layout(&mut rec0_truncated, &boot_parsed).is_none());
    }

    #[test]
    fn test_fragmented_mft_with_extension_record_continuation() {
        // Build a 24-cluster (96 KiB) NTFS volume image with a 3-extent fragmented $MFT:
        // - Cluster 0: boot sector (512B/sec, 8 sec/cluster = 4096B cluster, MFT at LCN 2, 1024B records)
        // - Extent 1 (VCN 0..5, LCN 2..7): records 0..20 (20 records)
        //     - Record 0 (seq 1): non-resident $ATTRIBUTE_LIST + VCN-0 $DATA (real_size = 40 * 1024)
        //     - Record 5 (seq 5): root dir "."
        //     - Record 15: stale extension of record 0 (wrong seq 99) -> must be ignored
        //     - Record 16: extension of record 0 (seq 1) supplying Extent 3 (VCN 8..10 at LCN 20, 2 clusters)
        //                  placed BEFORE record 17 to exercise out-of-order VCN splicing
        //     - Record 17: extension of record 0 (seq 1) supplying Extent 2 (VCN 5..8 at LCN 12, 3 clusters)
        //     - Record 18: dir "folder" (seq 2) under root 5
        //     - Record 19: file "in_ext1.txt" (100 bytes) under root 5
        // - Extent 2 (VCN 5..8, LCN 12..15): records 20..32 (12 records)
        //     - Record 20: file "ext2_first.bin" (2000 bytes) under root 5
        //     - Record 25: file "ext2_nested.log" (3500 bytes) under "folder" (18, seq 2)
        //     - Record 31: file "ext2_last.dat" (450 bytes) under root 5
        // - Extent 3 (VCN 8..10, LCN 20..22): records 32..40 (8 records)
        //     - Record 35: file "ext3_tail.txt" (700 bytes) under "folder" (18, seq 2)
        let cluster_size = 4096usize;
        let mft_lcn = 2u64;
        let mut img = vec![0u8; 24 * cluster_size];

        let boot = build_boot_sector(512, 8, mft_lcn, -10);
        img[0..boot.len()].copy_from_slice(&boot);

        let write_rec = |img: &mut [u8], lcn: usize, slot_in_ext: usize, rec: &[u8]| {
            let off = lcn * cluster_size + slot_in_ext * 1024;
            img[off..off + 1024].copy_from_slice(rec);
        };

        // Extent 1 at LCN 2 (5 clusters = records 0..20).
        let total_mft_bytes = 40 * 1024u64;
        write_rec(
            &mut img,
            2,
            0,
            &build_mft_record(
                0,
                1,
                MFT_FLAG_IN_USE,
                0,
                1,
                &[
                    build_nonresident_attr(ATTR_ATTR_LIST, 0, 4096, &[0x11, 0x01, 0x09, 0x00]),
                    build_file_name_attr(5, 5, 3, "$MFT"),
                    build_nonresident_data_attr(0, total_mft_bytes, &[0x11, 0x05, 0x02, 0x00]),
                ],
            ),
        );
        write_rec(
            &mut img,
            2,
            5,
            &build_mft_record(
                5,
                5,
                MFT_FLAG_IN_USE | MFT_FLAG_DIR,
                0,
                1,
                &[build_file_name_attr(5, 5, 3, ".")],
            ),
        );
        write_rec(
            &mut img,
            2,
            15,
            &build_mft_record(
                15,
                1,
                MFT_FLAG_IN_USE,
                make_ref(0, 99), // stale seq != 1: must be ignored
                1,
                &[build_nonresident_data_attr(5, 0, &[0x11, 0x03, 0x01, 0x00])],
            ),
        );
        write_rec(
            &mut img,
            2,
            16,
            &build_mft_record(
                16,
                1,
                MFT_FLAG_IN_USE,
                make_ref(0, 1),
                1,
                &[build_nonresident_data_attr(8, 0, &[0x11, 0x02, 0x14, 0x00])],
            ),
        );
        write_rec(
            &mut img,
            2,
            17,
            &build_mft_record(
                17,
                1,
                MFT_FLAG_IN_USE,
                make_ref(0, 1),
                1,
                &[build_nonresident_data_attr(5, 0, &[0x11, 0x03, 0x0C, 0x00])],
            ),
        );
        write_rec(
            &mut img,
            2,
            18,
            &build_mft_record(
                18,
                2,
                MFT_FLAG_IN_USE | MFT_FLAG_DIR,
                0,
                1,
                &[build_file_name_attr(5, 5, 1, "folder")],
            ),
        );
        write_rec(
            &mut img,
            2,
            19,
            &build_mft_record(
                19,
                1,
                MFT_FLAG_IN_USE,
                0,
                1,
                &[
                    build_file_name_attr(5, 5, 1, "in_ext1.txt"),
                    build_resident_attr(ATTR_DATA, &[1u8; 100]),
                ],
            ),
        );

        // Extent 2 at LCN 12 (3 clusters = records 20..32).
        write_rec(
            &mut img,
            12,
            0, // record 20
            &build_mft_record(
                20,
                1,
                MFT_FLAG_IN_USE,
                0,
                1,
                &[
                    build_file_name_attr(5, 5, 1, "ext2_first.bin"),
                    build_nonresident_data_attr(0, 2000, &[0x11, 0x01, 0x10, 0x00]),
                ],
            ),
        );
        write_rec(
            &mut img,
            12,
            5, // record 25
            &build_mft_record(
                25,
                1,
                MFT_FLAG_IN_USE,
                0,
                1,
                &[
                    build_file_name_attr(18, 2, 1, "ext2_nested.log"),
                    build_nonresident_data_attr(0, 3500, &[0x11, 0x01, 0x11, 0x00]),
                ],
            ),
        );
        write_rec(
            &mut img,
            12,
            11, // record 31
            &build_mft_record(
                31,
                1,
                MFT_FLAG_IN_USE,
                0,
                1,
                &[
                    build_file_name_attr(5, 5, 1, "ext2_last.dat"),
                    build_nonresident_data_attr(0, 450, &[0x11, 0x01, 0x12, 0x00]),
                ],
            ),
        );

        // Extent 3 at LCN 20 (2 clusters = records 32..40).
        write_rec(
            &mut img,
            20,
            3, // record 35
            &build_mft_record(
                35,
                1,
                MFT_FLAG_IN_USE,
                0,
                1,
                &[
                    build_file_name_attr(18, 2, 1, "ext3_tail.txt"),
                    build_nonresident_data_attr(0, 700, &[0x11, 0x01, 0x13, 0x00]),
                ],
            ),
        );

        let cancel = AtomicBool::new(false);
        let mut cursor = Cursor::new(img.clone());
        let tree = read_mft_from_reader(&mut cursor, PathBuf::from(r"C:\"), &cancel, &|_| {})
            .expect("read fragmented MFT volume");
        assert!(tree.used_mft());

        let root = tree.view(tree.root()).expect("root");
        // Files: $MFT (40960) + in_ext1.txt (100) + ext2_first.bin (2000) + ext2_nested.log (3500)
        //        + ext2_last.dat (450) + ext3_tail.txt (700) = 6 files, 1 dir ("folder").
        assert_eq!(root.files, 6);
        assert_eq!(root.dirs, 1);
        assert_eq!(root.size, total_mft_bytes + 100 + 2000 + 3500 + 450 + 700);

        for (name, expected_size) in [
            ("in_ext1.txt", 100u64),
            ("ext2_first.bin", 2000),
            ("ext2_nested.log", 3500),
            ("ext2_last.dat", 450),
            ("ext3_tail.txt", 700),
        ] {
            let hits = tree.search(tree.root(), name, 5, 0).unwrap();
            assert_eq!(hits.len(), 1, "expected '{name}' in tree");
            assert_eq!(hits[0].node.name, name);
            assert_eq!(hits[0].node.size, expected_size);
        }

        // Removing continuation record 17 must fall back cleanly with "missing $MFT continuation".
        let mut broken = img;
        let rec17_off = 2 * cluster_size + 17 * 1024;
        broken[rec17_off..rec17_off + 1024].fill(0);
        let mut cursor_broken = Cursor::new(broken);
        assert_eq!(
            read_mft_from_reader(&mut cursor_broken, PathBuf::from(r"C:\"), &cancel, &|_| {})
                .unwrap_err(),
            MftError::Fallback("missing $MFT continuation")
        );
    }

    #[cfg(windows)]
    #[test]
    fn test_windows_non_admin_fallback_and_subfolder_uses_walk() {
        let cancel = AtomicBool::new(false);

        // Volume root is detected, but non-elevated open fails and returns Fallback immediately
        // without walking C:\.
        assert_eq!(volume_root_drive(Path::new(r"C:\")), Some('C'));
        // CI runners are elevated, where opening the volume legitimately succeeds.
        if !crate::win::is_admin() {
            assert!(open_volume('C').is_err());
            assert_eq!(
                scan_volume(Path::new(r"C:\"), 'C', &cancel, &|_| {}).unwrap_err(),
                MftError::Fallback("open volume failed")
            );
        }

        // A temp subfolder is NOT a volume root, so scan() uses the walk (used_mft == false).
        let sub =
            std::env::temp_dir().join(format!("cleania_mft_walk_check_{}", std::process::id()));
        std::fs::create_dir_all(&sub).expect("create temp subfolder");
        std::fs::write(sub.join("hello.txt"), b"hello").expect("write temp file");

        assert_eq!(volume_root_drive(&sub), None);
        let tree = crate::analyze::scan(&sub, &cancel, |_| {}).expect("walk temp subfolder");
        assert!(!tree.used_mft());
        assert_eq!(tree.view(tree.root()).expect("root").size, 5);

        let _ = std::fs::remove_dir_all(&sub);
    }

    #[cfg(windows)]
    #[test]
    #[ignore = "requires elevated Administrator privileges to open raw NTFS volume"]
    fn mft_matches_walk() {
        let raw_temp = std::env::temp_dir();
        let canon_temp = std::fs::canonicalize(&raw_temp).expect("canonicalize TEMP");
        let temp_str = crate::util::strip_win_verbatim(&canon_temp.to_string_lossy());
        let temp_path = PathBuf::from(&temp_str);
        let drive = temp_str
            .chars()
            .next()
            .filter(char::is_ascii_alphabetic)
            .expect("TEMP drive letter")
            .to_ascii_uppercase();
        let drive_root = PathBuf::from(format!(r"{drive}:\"));

        let cancel = AtomicBool::new(false);
        let mft_tree = match scan_volume(&drive_root, drive, &cancel, &|_| {}) {
            Ok(tree) => tree,
            Err(MftError::Fallback(reason)) => {
                println!("scan_volume fallback reason: {reason}");
                panic!("expected MFT scan when run elevated, fell back: {reason}");
            }
            Err(MftError::Cancelled) => panic!("unexpected cancel"),
        };
        assert!(mft_tree.used_mft(), "expected MFT scan when run elevated");

        let walk_tree = crate::analyze::scan(&temp_path, &cancel, |_| {}).expect("walk TEMP");
        assert!(!walk_tree.used_mft());

        // Descend from MFT root along TEMP path components (case-insensitive).
        let mut cur_id = mft_tree.root();
        for seg in temp_str[2..].split('\\').filter(|s| !s.is_empty()) {
            let next = mft_tree
                .children(cur_id)
                .into_iter()
                .find(|c| c.name.eq_ignore_ascii_case(seg))
                .unwrap_or_else(|| panic!("segment '{seg}' not found in MFT tree for {temp_str}"));
            cur_id = next.id;
        }

        let mft_view = mft_tree.view(cur_id).expect("MFT TEMP view");
        let walk_view = walk_tree.view(walk_tree.root()).expect("walk TEMP view");

        let file_diff = mft_view.files.abs_diff(walk_view.files);
        let size_diff = mft_view.size.abs_diff(walk_view.size);
        let max_file_diff = (walk_view.files / 100).max(1);
        let max_size_diff = (walk_view.size / 100).max(1);

        assert!(
            file_diff <= max_file_diff,
            "TEMP file count mismatch: mft={} walk={} (diff={file_diff}, allowed={max_file_diff})",
            mft_view.files,
            walk_view.files
        );
        assert!(
            size_diff <= max_size_diff,
            "TEMP size mismatch: mft={} walk={} (diff={size_diff}, allowed={max_size_diff})",
            mft_view.size,
            walk_view.size
        );
    }
}
