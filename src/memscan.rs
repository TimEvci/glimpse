use std::ffi::c_void;
use std::fs::File;
use std::io;
use std::ops::Range;
use std::os::fd::{AsRawFd, RawFd};
use std::path::Path;

mod os {
    use std::ffi::c_void;

    #[cfg(target_os = "macos")]
    pub const SEEK_HOLE: i32 = 3;
    #[cfg(target_os = "macos")]
    pub const SEEK_DATA: i32 = 4;
    #[cfg(target_os = "macos")]
    pub const SC_PAGESIZE: i32 = 29;

    #[cfg(not(target_os = "macos"))]
    pub const SEEK_DATA: i32 = 3;
    #[cfg(not(target_os = "macos"))]
    pub const SEEK_HOLE: i32 = 4;
    #[cfg(not(target_os = "macos"))]
    pub const SC_PAGESIZE: i32 = 30;

    pub const ENXIO: i32 = 6;

    unsafe extern "C" {
        pub fn lseek(fd: i32, offset: i64, whence: i32) -> i64;
        pub fn mincore(addr: *const c_void, len: usize, vec: *mut u8) -> i32;
        pub fn sysconf(name: i32) -> isize;
    }
}

/// Returns the host OS page size in bytes.
pub fn page_size() -> usize {
    let ps = unsafe { os::sysconf(os::SC_PAGESIZE) };
    if ps > 0 { ps as usize } else { 4096 }
}

/// Queries non-hole data extents of an open file descriptor up to `len` bytes
/// using POSIX `lseek(SEEK_DATA)` and `lseek(SEEK_HOLE)`.
///
/// Returns `Err` if the host filesystem or OS does not support `SEEK_DATA`/`SEEK_HOLE`
/// (allowing callers to safely fall back to scanning the full range).
pub fn file_data_extents(fd: RawFd, len: usize) -> io::Result<Vec<Range<usize>>> {
    if len == 0 {
        return Ok(Vec::new());
    }
    let len_i64 = i64::try_from(len)
        .map_err(|_| io::Error::new(io::ErrorKind::InvalidInput, "len overflow"))?;
    let mut extents: Vec<Range<usize>> = Vec::new();
    let mut offset: i64 = 0;

    while offset < len_i64 {
        let data_start = unsafe { os::lseek(fd, offset, os::SEEK_DATA) };
        if data_start < 0 {
            let err = io::Error::last_os_error();
            if err.raw_os_error() == Some(os::ENXIO) {
                break;
            }
            return Err(err);
        }
        if data_start >= len_i64 {
            break;
        }
        let hole_start = unsafe { os::lseek(fd, data_start, os::SEEK_HOLE) };
        if hole_start < 0 {
            return Err(io::Error::last_os_error());
        }
        let start = data_start as usize;
        let end = (hole_start as usize).min(len);
        if end <= start {
            return Err(io::Error::other("lseek SEEK_HOLE did not advance"));
        }
        if let Some(last) = extents.last_mut()
            && last.end >= start
        {
            last.end = last.end.max(end);
        } else {
            extents.push(start..end);
        }
        offset = hole_start;
    }
    Ok(extents)
}

/// Opens `path` and queries its non-hole data extents up to `len` bytes.
pub fn file_data_extents_path(path: &Path, len: usize) -> io::Result<Vec<Range<usize>>> {
    let f = File::open(path)?;
    file_data_extents(f.as_raw_fd(), len)
}

/// Queries which pages of `[ptr, ptr + len)` are currently resident in physical memory
/// using `mincore`, returning sorted, coalesced byte ranges relative to `ptr`.
pub fn resident_ranges(ptr: *const u8, len: usize) -> io::Result<Vec<Range<usize>>> {
    if len == 0 {
        return Ok(Vec::new());
    }
    let ps = page_size();
    let addr = ptr as usize;
    let base = addr & !(ps - 1);
    let lead = addr - base;
    let aligned_len = lead + len;
    let num_pages = aligned_len.div_ceil(ps);

    let mut vec = vec![0u8; num_pages];
    let rc = unsafe { os::mincore(base as *const c_void, aligned_len, vec.as_mut_ptr()) };
    if rc != 0 {
        return Err(io::Error::last_os_error());
    }

    let mut ranges = Vec::new();
    let mut i = 0;
    while i < num_pages {
        if vec[i] & 1 == 0 {
            i += 1;
            continue;
        }
        let run_start = i;
        while i < num_pages && (vec[i] & 1) != 0 {
            i += 1;
        }
        let byte_start = (run_start * ps).saturating_sub(lead);
        let byte_end = (i * ps).saturating_sub(lead).min(len);
        if byte_start < byte_end {
            ranges.push(byte_start..byte_end);
        }
    }
    Ok(ranges)
}

/// Counts the number of resident pages in `[ptr, ptr + len)` via `mincore`.
#[allow(dead_code)]
pub fn resident_page_count(ptr: *const u8, len: usize) -> io::Result<usize> {
    if len == 0 {
        return Ok(0);
    }
    let ps = page_size();
    let addr = ptr as usize;
    let base = addr & !(ps - 1);
    let lead = addr - base;
    let aligned_len = lead + len;
    let num_pages = aligned_len.div_ceil(ps);

    let mut vec = vec![0u8; num_pages];
    let rc = unsafe { os::mincore(base as *const c_void, aligned_len, vec.as_mut_ptr()) };
    if rc != 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(vec.iter().filter(|&&b| b & 1 != 0).count())
}

/// Merges two slices of byte ranges into a sorted, non-overlapping, coalesced list
/// clamped to `[0, limit)`.
pub fn merge_ranges(a: &[Range<usize>], b: &[Range<usize>], limit: usize) -> Vec<Range<usize>> {
    let mut all: Vec<Range<usize>> = Vec::with_capacity(a.len() + b.len());
    for r in a.iter().chain(b.iter()) {
        let start = r.start.min(limit);
        let end = r.end.min(limit);
        if start < end {
            all.push(start..end);
        }
    }
    all.sort_unstable_by_key(|r| (r.start, r.end));
    let mut out: Vec<Range<usize>> = Vec::with_capacity(all.len());
    for r in all {
        if let Some(last) = out.last_mut()
            && r.start <= last.end
        {
            last.end = last.end.max(r.end);
        } else {
            out.push(r);
        }
    }
    out
}

/// Computes the active byte ranges to scan for `[ptr, ptr + len)` by taking the union
/// of `snapshot_extents` (from `lseek`) and resident pages (from `mincore`).
///
/// Safely falls back to `[0..len]` if `snapshot_extents` is `None` or if `mincore` fails.
pub fn active_ranges(
    ptr: *const u8,
    len: usize,
    snapshot_extents: Option<&[Range<usize>]>,
) -> Vec<Range<usize>> {
    if len == 0 {
        return Vec::new();
    }
    let Some(extents) = snapshot_extents else {
        return std::iter::once(0..len).collect();
    };
    match resident_ranges(ptr, len) {
        Ok(resident) => merge_ranges(extents, &resident, len),
        Err(_) => std::iter::once(0..len).collect(),
    }
}

/// Reference scalar byte-by-byte needle counter matching the original `linux.rs` implementation.
#[allow(dead_code)]
pub fn count_reference(hay: &[u8], needle: &[u8]) -> usize {
    if needle.is_empty() {
        return 0;
    }
    let first = needle[0];
    let mut n = 0;
    let mut i = 0;
    while let Some(p) = hay[i..].iter().position(|&b| b == first) {
        let at = i + p;
        if hay[at..].starts_with(needle) {
            n += 1;
        }
        i = at + 1;
        if i + needle.len() > hay.len() {
            break;
        }
    }
    n
}

struct Pattern {
    bytes: Vec<u8>,
    needle_idx: usize,
    /// Index of the first non-zero byte in `bytes`.
    anchor_off: usize,
}

struct ZeroPattern {
    len: usize,
    needle_idx: usize,
}

enum Prefilter {
    None,
    /// Up to 8 distinct non-zero anchor bytes, scanned via SIMD/SWAR broadcast compare.
    Small([u8; 8], usize),
    /// More than 8 distinct non-zero anchor bytes, scanned via a 256-byte L1 lookup table.
    Table(Box<[u8; 256]>),
}

/// Compiled single-pass multi-pattern matcher for both Latin-1 (UTF-8) and UTF-16LE encodings
/// of a deduplicated set of needles.
pub struct MultiMatcher {
    needles: Vec<String>,
    patterns: Vec<Pattern>,
    /// Indices into `patterns` grouped by `anchor_byte`.
    buckets: Vec<Vec<usize>>,
    zero_patterns: Vec<ZeroPattern>,
    prefilter: Prefilter,
    max_pat_len: usize,
    max_anchor_off: usize,
}

impl MultiMatcher {
    /// Compiles deduplicated `needles` (both `as_bytes()` and UTF-16LE) into a single matcher.
    pub fn new(input_needles: &[String]) -> Self {
        let mut needles: Vec<String> = Vec::new();
        for s in input_needles {
            if !needles.contains(s) {
                needles.push(s.clone());
            }
        }

        let mut patterns = Vec::new();
        let mut buckets: Vec<Vec<usize>> = vec![Vec::new(); 256];
        let mut zero_patterns = Vec::new();
        let mut max_pat_len = 0usize;
        let mut max_anchor_off = 0usize;

        for (needle_idx, needle) in needles.iter().enumerate() {
            if needle.is_empty() {
                continue;
            }
            let latin1 = needle.as_bytes().to_vec();
            let utf16: Vec<u8> = needle
                .encode_utf16()
                .flat_map(|u| u.to_le_bytes())
                .collect();
            for bytes in [latin1, utf16] {
                if bytes.is_empty() {
                    continue;
                }
                if let Some(anchor_off) = bytes.iter().position(|&b| b != 0) {
                    let anchor_byte = bytes[anchor_off];
                    max_pat_len = max_pat_len.max(bytes.len());
                    max_anchor_off = max_anchor_off.max(anchor_off);
                    let pat_idx = patterns.len();
                    patterns.push(Pattern {
                        bytes,
                        needle_idx,
                        anchor_off,
                    });
                    buckets[anchor_byte as usize].push(pat_idx);
                } else {
                    zero_patterns.push(ZeroPattern {
                        len: bytes.len(),
                        needle_idx,
                    });
                }
            }
        }

        let mut distinct = Vec::new();
        for (b, bucket) in buckets.iter().enumerate() {
            if !bucket.is_empty() {
                distinct.push(b as u8);
            }
        }

        let prefilter = if distinct.is_empty() {
            Prefilter::None
        } else if distinct.len() <= 8 {
            let mut arr = [distinct[0]; 8];
            for (i, &b) in distinct.iter().enumerate() {
                arr[i] = b;
            }
            Prefilter::Small(arr, distinct.len())
        } else {
            let mut table = [0u8; 256];
            for &b in &distinct {
                table[b as usize] = 1;
            }
            Prefilter::Table(Box::new(table))
        };

        Self {
            needles,
            patterns,
            buckets,
            zero_patterns,
            prefilter,
            max_pat_len,
            max_anchor_off,
        }
    }

    /// Scans guest memory `[ptr, ptr + len)` using the union of `snapshot_extents` and
    /// `mincore` resident pages, without faulting unpopulated sparse zero holes.
    ///
    /// # Safety
    ///
    /// `ptr` must be valid for reads of `len` bytes for the duration of the call, and no
    /// concurrent writes may occur to `[ptr, ptr + len)` while scanning.
    pub unsafe fn scan_memory(
        &self,
        ptr: *const u8,
        len: usize,
        snapshot_extents: Option<&[Range<usize>]>,
    ) -> Vec<(String, usize)> {
        if self.needles.is_empty() {
            return Vec::new();
        }
        if self.patterns.is_empty() && self.zero_patterns.is_empty() {
            return self.needles.iter().map(|s| (s.clone(), 0)).collect();
        }
        let ranges = active_ranges(ptr, len, snapshot_extents);
        let ram = unsafe { std::slice::from_raw_parts(ptr, len) };
        self.scan_ranges(ram, &ranges)
    }

    /// Scans only the specified sorted, non-overlapping `ranges` inside `ram`, treating
    /// all bytes outside `ranges` as virtual zero bytes without reading them.
    pub fn scan_ranges(&self, ram: &[u8], ranges: &[Range<usize>]) -> Vec<(String, usize)> {
        let mut counts = vec![0usize; self.needles.len()];
        if self.needles.is_empty() || (self.patterns.is_empty() && self.zero_patterns.is_empty()) {
            return self.needles.iter().cloned().zip(counts).collect();
        }

        let total_len = ram.len();

        // Fast path: no active spans at all (entire buffer is a zero hole).
        if ranges.is_empty() {
            for zp in &self.zero_patterns {
                counts[zp.needle_idx] += total_len.saturating_sub(zp.len - 1);
            }
            return self.needles.iter().cloned().zip(counts).collect();
        }

        let total_active: usize = ranges.iter().map(|r| r.len()).sum();
        let max_threads = std::thread::available_parallelism()
            .map(|n| n.get())
            .unwrap_or(1)
            .min(16);
        let num_threads = if total_active < 256 * 1024 || max_threads <= 1 {
            1
        } else {
            max_threads
        };

        // Build work chunks by splitting large spans so all cores stay balanced even when
        // there is a single large contiguous span (or fallback full-slice scan).
        let target_chunk = (total_active / num_threads).max(64 * 1024);
        let mut work: Vec<WorkItem> = Vec::with_capacity(ranges.len());
        for (span_idx, r) in ranges.iter().enumerate() {
            let mut off = r.start;
            while off < r.end {
                let end = (off + target_chunk).min(r.end);
                work.push(WorkItem {
                    span_idx,
                    sub_start: off,
                    sub_end: end,
                });
                off = end;
            }
        }

        let track_zeros = !self.zero_patterns.is_empty();

        if num_threads == 1 {
            let mut zero_stats = if track_zeros {
                Vec::with_capacity(work.len())
            } else {
                Vec::new()
            };
            for item in &work {
                let span = &ram[ranges[item.span_idx].clone()];
                let rel_lo = item.sub_start - ranges[item.span_idx].start;
                let rel_hi = item.sub_end - ranges[item.span_idx].start;
                self.scan_slice_range(span, rel_lo, rel_hi, &mut counts);
                if track_zeros {
                    zero_stats.push((
                        item.sub_start,
                        item.sub_end,
                        self.scan_zero_runs(&ram[item.sub_start..item.sub_end]),
                    ));
                }
            }
            if track_zeros {
                self.combine_zero_stats(&zero_stats, total_len, &mut counts);
            }
        } else {
            // Partition `work` into `num_threads` contiguous groups of roughly equal byte size.
            let mut groups: Vec<&[WorkItem]> = Vec::with_capacity(num_threads);
            let bytes_per_thread = total_active.div_ceil(num_threads);
            let mut g_start = 0;
            while g_start < work.len() {
                let mut g_end = g_start;
                let mut acc = 0usize;
                while g_end < work.len() && (acc < bytes_per_thread || g_end == g_start) {
                    acc += work[g_end].sub_end - work[g_end].sub_start;
                    g_end += 1;
                }
                groups.push(&work[g_start..g_end]);
                g_start = g_end;
            }

            type WorkerResult = (Vec<usize>, Vec<(usize, usize, ZeroChunkStats)>);
            let results: Vec<WorkerResult> = std::thread::scope(|s| {
                let mut handles = Vec::with_capacity(groups.len());
                for group in groups {
                    handles.push(s.spawn(move || {
                        let mut local_counts = vec![0usize; self.needles.len()];
                        let mut local_zeros = if track_zeros {
                            Vec::with_capacity(group.len())
                        } else {
                            Vec::new()
                        };
                        for item in group {
                            let span = &ram[ranges[item.span_idx].clone()];
                            let rel_lo = item.sub_start - ranges[item.span_idx].start;
                            let rel_hi = item.sub_end - ranges[item.span_idx].start;
                            self.scan_slice_range(span, rel_lo, rel_hi, &mut local_counts);
                            if track_zeros {
                                local_zeros.push((
                                    item.sub_start,
                                    item.sub_end,
                                    self.scan_zero_runs(&ram[item.sub_start..item.sub_end]),
                                ));
                            }
                        }
                        (local_counts, local_zeros)
                    }));
                }
                handles.into_iter().map(|h| h.join().unwrap()).collect()
            });

            let mut all_zeros = if track_zeros {
                Vec::with_capacity(work.len())
            } else {
                Vec::new()
            };
            for (local_counts, local_zeros) in results {
                for (dst, src) in counts.iter_mut().zip(local_counts) {
                    *dst += src;
                }
                if track_zeros {
                    all_zeros.extend(local_zeros);
                }
            }
            if track_zeros {
                self.combine_zero_stats(&all_zeros, total_len, &mut counts);
            }
        }

        // Check boundary crossings between active spans and virtual zero holes without
        // ever reading hole pages.
        if !self.patterns.is_empty() && (self.max_pat_len > 1 || self.max_anchor_off > 0) {
            self.scan_boundaries(ram, ranges, &mut counts);
        }

        self.needles.iter().cloned().zip(counts).collect()
    }

    /// Scans virtual boundary windows at the head and tail of each active span to capture
    /// any match crossing into or out of a sparse zero hole (e.g., UTF-16LE trailing zero
    /// bytes or leading-zero needles), without faulting any hole pages.
    fn scan_boundaries(&self, ram: &[u8], ranges: &[Range<usize>], counts: &mut [usize]) {
        let total_len = ram.len();
        let mut buf: Vec<u8> = Vec::with_capacity(self.max_pat_len * 2);

        for (i, r) in ranges.iter().enumerate() {
            let prev_end = if i == 0 { 0 } else { ranges[i - 1].end };

            // 1. Head boundary: matches starting in the hole `[prev_end, r.start)` and
            // crossing into `r` (only possible when a pattern has leading zero bytes).
            if self.max_anchor_off > 0 && r.start > prev_end {
                let win_start = r.start.saturating_sub(self.max_anchor_off).max(prev_end);
                let win_end = (r.start + self.max_pat_len - 1).min(total_len);
                if win_start < r.start && win_end > r.start {
                    fill_virtual(ram, ranges, i, win_start, win_end, &mut buf);
                    let boundary_rel = r.start - win_start;
                    self.scan_buffer_filtered(&buf, counts, |pos, _pat_len| pos < boundary_rel);
                }
            }

            // 2. Tail boundary: matches starting inside `r` (`pos in [r.start, r.end)`)
            // and extending past `r.end` into the trailing hole (or across a short hole).
            if self.max_pat_len > 1 && r.end < total_len {
                let win_start = r.end.saturating_sub(self.max_pat_len - 1).max(r.start);
                let win_end = (r.end + self.max_pat_len - 1).min(total_len);
                if win_start < r.end && win_end > r.end {
                    fill_virtual(ram, ranges, i, win_start, win_end, &mut buf);
                    let boundary_rel = r.end - win_start;
                    self.scan_buffer_filtered(&buf, counts, |pos, pat_len| {
                        pos < boundary_rel && pos + pat_len > boundary_rel
                    });
                }
            }
        }
    }

    /// Scans a small virtual boundary buffer, counting matches that satisfy `accept(pos, pat_len)`.
    fn scan_buffer_filtered<F>(&self, buf: &[u8], counts: &mut [usize], accept: F)
    where
        F: Fn(usize, usize) -> bool,
    {
        for (anchor_pos, &b) in buf.iter().enumerate() {
            let bucket = &self.buckets[b as usize];
            if bucket.is_empty() {
                continue;
            }
            for &pat_idx in bucket {
                let pat = &self.patterns[pat_idx];
                if anchor_pos >= pat.anchor_off {
                    let pos = anchor_pos - pat.anchor_off;
                    let plen = pat.bytes.len();
                    if pos + plen <= buf.len()
                        && accept(pos, plen)
                        && buf[pos..pos + plen] == pat.bytes
                    {
                        counts[pat.needle_idx] += 1;
                    }
                }
            }
        }
    }

    /// Scans `span` for all non-all-zero pattern matches whose starting position `pos`
    /// lies in `[start_lo, start_hi)` and whose entire match lies within `span`.
    fn scan_slice_range(
        &self,
        span: &[u8],
        start_lo: usize,
        start_hi: usize,
        counts: &mut [usize],
    ) {
        if self.patterns.is_empty() || start_lo >= start_hi {
            return;
        }
        let scan_end = (start_hi + self.max_anchor_off).min(span.len());
        match &self.prefilter {
            Prefilter::None => {}
            Prefilter::Small(bytes, count) => {
                self.scan_small_prefilter(
                    span,
                    start_lo,
                    start_hi,
                    scan_end,
                    (*bytes, *count),
                    counts,
                );
            }
            Prefilter::Table(table) => {
                self.scan_table_prefilter(span, start_lo, start_hi, scan_end, table, counts);
            }
        }
    }

    #[inline]
    fn verify_anchor(
        &self,
        span: &[u8],
        anchor_pos: usize,
        start_lo: usize,
        start_hi: usize,
        counts: &mut [usize],
    ) {
        let b = span[anchor_pos];
        for &pat_idx in &self.buckets[b as usize] {
            let pat = &self.patterns[pat_idx];
            if anchor_pos >= pat.anchor_off {
                let pos = anchor_pos - pat.anchor_off;
                let plen = pat.bytes.len();
                if pos >= start_lo
                    && pos < start_hi
                    && pos + plen <= span.len()
                    && span[pos..pos + plen] == pat.bytes
                {
                    counts[pat.needle_idx] += 1;
                }
            }
        }
    }

    fn scan_small_prefilter(
        &self,
        span: &[u8],
        start_lo: usize,
        start_hi: usize,
        scan_end: usize,
        small: ([u8; 8], usize),
        counts: &mut [usize],
    ) {
        #[cfg(target_arch = "x86_64")]
        unsafe {
            self.scan_small_sse2(span, start_lo, start_hi, scan_end, small, counts);
        }
        #[cfg(target_arch = "aarch64")]
        unsafe {
            self.scan_small_neon(span, start_lo, start_hi, scan_end, small, counts);
        }
        #[cfg(not(any(target_arch = "x86_64", target_arch = "aarch64")))]
        {
            self.scan_small_swar(span, start_lo, start_hi, scan_end, small, counts);
        }
    }

    #[cfg(target_arch = "x86_64")]
    #[target_feature(enable = "sse2")]
    unsafe fn scan_small_sse2(
        &self,
        span: &[u8],
        start_lo: usize,
        start_hi: usize,
        scan_end: usize,
        (bytes, count): ([u8; 8], usize),
        counts: &mut [usize],
    ) {
        use std::arch::x86_64::*;

        let ptr = span.as_ptr();
        let mut i = start_lo;

        let v0 = _mm_set1_epi8(bytes[0] as i8);
        let v1 = _mm_set1_epi8(bytes[1] as i8);
        let v2 = _mm_set1_epi8(bytes[2] as i8);
        let v3 = _mm_set1_epi8(bytes[3] as i8);
        let v4 = _mm_set1_epi8(bytes[4] as i8);
        let v5 = _mm_set1_epi8(bytes[5] as i8);
        let v6 = _mm_set1_epi8(bytes[6] as i8);
        let v7 = _mm_set1_epi8(bytes[7] as i8);

        match count {
            1 => {
                while i + 32 <= scan_end {
                    let a = unsafe { _mm_loadu_si128(ptr.add(i) as *const __m128i) };
                    let b = unsafe { _mm_loadu_si128(ptr.add(i + 16) as *const __m128i) };
                    let ma = _mm_movemask_epi8(_mm_cmpeq_epi8(a, v0)) as u32;
                    let mb = _mm_movemask_epi8(_mm_cmpeq_epi8(b, v0)) as u32;
                    let mut m = ma | (mb << 16);
                    while m != 0 {
                        let lane = m.trailing_zeros() as usize;
                        self.verify_anchor(span, i + lane, start_lo, start_hi, counts);
                        m &= m - 1;
                    }
                    i += 32;
                }
            }
            2 => {
                while i + 16 <= scan_end {
                    let a = unsafe { _mm_loadu_si128(ptr.add(i) as *const __m128i) };
                    let eq = _mm_or_si128(_mm_cmpeq_epi8(a, v0), _mm_cmpeq_epi8(a, v1));
                    let mut m = _mm_movemask_epi8(eq) as u32;
                    while m != 0 {
                        let lane = m.trailing_zeros() as usize;
                        self.verify_anchor(span, i + lane, start_lo, start_hi, counts);
                        m &= m - 1;
                    }
                    i += 16;
                }
            }
            3 => {
                while i + 16 <= scan_end {
                    let a = unsafe { _mm_loadu_si128(ptr.add(i) as *const __m128i) };
                    let eq = _mm_or_si128(
                        _mm_or_si128(_mm_cmpeq_epi8(a, v0), _mm_cmpeq_epi8(a, v1)),
                        _mm_cmpeq_epi8(a, v2),
                    );
                    let mut m = _mm_movemask_epi8(eq) as u32;
                    while m != 0 {
                        let lane = m.trailing_zeros() as usize;
                        self.verify_anchor(span, i + lane, start_lo, start_hi, counts);
                        m &= m - 1;
                    }
                    i += 16;
                }
            }
            4 => {
                while i + 16 <= scan_end {
                    let a = unsafe { _mm_loadu_si128(ptr.add(i) as *const __m128i) };
                    let eq = _mm_or_si128(
                        _mm_or_si128(_mm_cmpeq_epi8(a, v0), _mm_cmpeq_epi8(a, v1)),
                        _mm_or_si128(_mm_cmpeq_epi8(a, v2), _mm_cmpeq_epi8(a, v3)),
                    );
                    let mut m = _mm_movemask_epi8(eq) as u32;
                    while m != 0 {
                        let lane = m.trailing_zeros() as usize;
                        self.verify_anchor(span, i + lane, start_lo, start_hi, counts);
                        m &= m - 1;
                    }
                    i += 16;
                }
            }
            _ => {
                while i + 16 <= scan_end {
                    let a = unsafe { _mm_loadu_si128(ptr.add(i) as *const __m128i) };
                    let lo = _mm_or_si128(
                        _mm_or_si128(_mm_cmpeq_epi8(a, v0), _mm_cmpeq_epi8(a, v1)),
                        _mm_or_si128(_mm_cmpeq_epi8(a, v2), _mm_cmpeq_epi8(a, v3)),
                    );
                    let hi = _mm_or_si128(
                        _mm_or_si128(_mm_cmpeq_epi8(a, v4), _mm_cmpeq_epi8(a, v5)),
                        _mm_or_si128(_mm_cmpeq_epi8(a, v6), _mm_cmpeq_epi8(a, v7)),
                    );
                    let mut m = _mm_movemask_epi8(_mm_or_si128(lo, hi)) as u32;
                    while m != 0 {
                        let lane = m.trailing_zeros() as usize;
                        self.verify_anchor(span, i + lane, start_lo, start_hi, counts);
                        m &= m - 1;
                    }
                    i += 16;
                }
            }
        }

        while i < scan_end {
            if !self.buckets[span[i] as usize].is_empty() {
                self.verify_anchor(span, i, start_lo, start_hi, counts);
            }
            i += 1;
        }
    }

    #[cfg(target_arch = "aarch64")]
    #[target_feature(enable = "neon")]
    unsafe fn scan_small_neon(
        &self,
        span: &[u8],
        start_lo: usize,
        start_hi: usize,
        scan_end: usize,
        (bytes, count): ([u8; 8], usize),
        counts: &mut [usize],
    ) {
        use std::arch::aarch64::*;

        let ptr = span.as_ptr();
        let mut i = start_lo;
        let v0 = vdupq_n_u8(bytes[0]);
        let v1 = vdupq_n_u8(bytes[1]);
        let v2 = vdupq_n_u8(bytes[2]);
        let v3 = vdupq_n_u8(bytes[3]);
        let v4 = vdupq_n_u8(bytes[4]);
        let v5 = vdupq_n_u8(bytes[5]);
        let v6 = vdupq_n_u8(bytes[6]);
        let v7 = vdupq_n_u8(bytes[7]);
        let mut tmp = [0u8; 16];

        while i + 16 <= scan_end {
            let a = unsafe { vld1q_u8(ptr.add(i)) };
            let eq = match count {
                1 => vceqq_u8(a, v0),
                2 => vorrq_u8(vceqq_u8(a, v0), vceqq_u8(a, v1)),
                3 => vorrq_u8(vorrq_u8(vceqq_u8(a, v0), vceqq_u8(a, v1)), vceqq_u8(a, v2)),
                4 => vorrq_u8(
                    vorrq_u8(vceqq_u8(a, v0), vceqq_u8(a, v1)),
                    vorrq_u8(vceqq_u8(a, v2), vceqq_u8(a, v3)),
                ),
                _ => {
                    let lo = vorrq_u8(
                        vorrq_u8(vceqq_u8(a, v0), vceqq_u8(a, v1)),
                        vorrq_u8(vceqq_u8(a, v2), vceqq_u8(a, v3)),
                    );
                    let hi = vorrq_u8(
                        vorrq_u8(vceqq_u8(a, v4), vceqq_u8(a, v5)),
                        vorrq_u8(vceqq_u8(a, v6), vceqq_u8(a, v7)),
                    );
                    vorrq_u8(lo, hi)
                }
            };
            if vmaxvq_u8(eq) != 0 {
                unsafe { vst1q_u8(tmp.as_mut_ptr(), eq) };
                for (lane, &m) in tmp.iter().enumerate() {
                    if m != 0 {
                        self.verify_anchor(span, i + lane, start_lo, start_hi, counts);
                    }
                }
            }
            i += 16;
        }

        while i < scan_end {
            if !self.buckets[span[i] as usize].is_empty() {
                self.verify_anchor(span, i, start_lo, start_hi, counts);
            }
            i += 1;
        }
    }

    #[cfg_attr(any(target_arch = "x86_64", target_arch = "aarch64"), allow(dead_code))]
    fn scan_small_swar(
        &self,
        span: &[u8],
        start_lo: usize,
        start_hi: usize,
        scan_end: usize,
        (bytes, count): ([u8; 8], usize),
        counts: &mut [usize],
    ) {
        const LO: u64 = 0x0101_0101_0101_0101;
        const HI: u64 = 0x8080_8080_8080_8080;

        #[inline(always)]
        fn has_byte(word: u64, splat: u64) -> u64 {
            let x = word ^ splat;
            x.wrapping_sub(LO) & !x & HI
        }

        let s: [u64; 8] = bytes.map(|b| LO.wrapping_mul(b as u64));

        let mut i = start_lo;
        while i + 8 <= scan_end {
            let w = u64::from_le_bytes(span[i..i + 8].try_into().unwrap());
            let mut m = match count {
                1 => has_byte(w, s[0]),
                2 => has_byte(w, s[0]) | has_byte(w, s[1]),
                3 => has_byte(w, s[0]) | has_byte(w, s[1]) | has_byte(w, s[2]),
                4 => has_byte(w, s[0]) | has_byte(w, s[1]) | has_byte(w, s[2]) | has_byte(w, s[3]),
                _ => {
                    has_byte(w, s[0])
                        | has_byte(w, s[1])
                        | has_byte(w, s[2])
                        | has_byte(w, s[3])
                        | has_byte(w, s[4])
                        | has_byte(w, s[5])
                        | has_byte(w, s[6])
                        | has_byte(w, s[7])
                }
            };
            while m != 0 {
                let lane = (m.trailing_zeros() >> 3) as usize;
                self.verify_anchor(span, i + lane, start_lo, start_hi, counts);
                m &= m - 1;
            }
            i += 8;
        }
        while i < scan_end {
            if !self.buckets[span[i] as usize].is_empty() {
                self.verify_anchor(span, i, start_lo, start_hi, counts);
            }
            i += 1;
        }
    }

    fn scan_table_prefilter(
        &self,
        span: &[u8],
        start_lo: usize,
        start_hi: usize,
        scan_end: usize,
        table: &[u8; 256],
        counts: &mut [usize],
    ) {
        let mut i = start_lo;
        while i + 8 <= scan_end {
            let w = u64::from_le_bytes(span[i..i + 8].try_into().unwrap());
            if w == 0 {
                i += 8;
                continue;
            }
            let hit = table[span[i] as usize]
                | table[span[i + 1] as usize]
                | table[span[i + 2] as usize]
                | table[span[i + 3] as usize]
                | table[span[i + 4] as usize]
                | table[span[i + 5] as usize]
                | table[span[i + 6] as usize]
                | table[span[i + 7] as usize];
            if hit != 0 {
                for lane in 0..8 {
                    if table[span[i + lane] as usize] != 0 {
                        self.verify_anchor(span, i + lane, start_lo, start_hi, counts);
                    }
                }
            }
            i += 8;
        }
        while i < scan_end {
            if table[span[i] as usize] != 0 {
                self.verify_anchor(span, i, start_lo, start_hi, counts);
            }
            i += 1;
        }
    }

    fn scan_zero_runs(&self, slice: &[u8]) -> ZeroChunkStats {
        let mut internal_hits = vec![0usize; self.zero_patterns.len()];
        let mut leading_zeros = 0usize;
        let mut seen_nonzero = false;
        let mut cur_run = 0usize;

        let mut i = 0;
        let len = slice.len();
        while i + 8 <= len {
            let w = u64::from_le_bytes(slice[i..i + 8].try_into().unwrap());
            if w == 0 {
                cur_run += 8;
                i += 8;
                continue;
            }
            for k in 0..8 {
                if slice[i + k] == 0 {
                    cur_run += 1;
                } else {
                    if !seen_nonzero {
                        leading_zeros = cur_run;
                        seen_nonzero = true;
                    } else if cur_run > 0 {
                        for (idx, zp) in self.zero_patterns.iter().enumerate() {
                            internal_hits[idx] += cur_run.saturating_sub(zp.len - 1);
                        }
                    }
                    cur_run = 0;
                }
            }
            i += 8;
        }
        while i < len {
            if slice[i] == 0 {
                cur_run += 1;
            } else {
                if !seen_nonzero {
                    leading_zeros = cur_run;
                    seen_nonzero = true;
                } else if cur_run > 0 {
                    for (idx, zp) in self.zero_patterns.iter().enumerate() {
                        internal_hits[idx] += cur_run.saturating_sub(zp.len - 1);
                    }
                }
                cur_run = 0;
            }
            i += 1;
        }

        if !seen_nonzero {
            ZeroChunkStats {
                leading_zeros: len,
                trailing_zeros: len,
                all_zero: true,
                internal_hits,
            }
        } else {
            ZeroChunkStats {
                leading_zeros,
                trailing_zeros: cur_run,
                all_zero: false,
                internal_hits,
            }
        }
    }

    fn combine_zero_stats(
        &self,
        chunks: &[(usize, usize, ZeroChunkStats)],
        total_len: usize,
        counts: &mut [usize],
    ) {
        let mut cur_zero_run = 0usize;
        let mut prev_end = 0usize;

        for (start, end, st) in chunks {
            // Add any skipped hole before this chunk.
            cur_zero_run += start - prev_end;
            if st.all_zero {
                cur_zero_run += end - start;
            } else {
                cur_zero_run += st.leading_zeros;
                for (idx, zp) in self.zero_patterns.iter().enumerate() {
                    counts[zp.needle_idx] += cur_zero_run.saturating_sub(zp.len - 1);
                    counts[zp.needle_idx] += st.internal_hits[idx];
                }
                cur_zero_run = st.trailing_zeros;
            }
            prev_end = *end;
        }

        // Add trailing hole after the last chunk.
        cur_zero_run += total_len - prev_end;
        for zp in &self.zero_patterns {
            counts[zp.needle_idx] += cur_zero_run.saturating_sub(zp.len - 1);
        }
    }
}

struct WorkItem {
    span_idx: usize,
    sub_start: usize,
    sub_end: usize,
}

struct ZeroChunkStats {
    leading_zeros: usize,
    trailing_zeros: usize,
    all_zero: bool,
    internal_hits: Vec<usize>,
}

/// Populates `buf` with bytes from `[win_start, win_end)`, copying from active spans
/// overlapping that window and filling any hole gaps with `0x00` without touching hole memory.
fn fill_virtual(
    ram: &[u8],
    ranges: &[Range<usize>],
    hint_idx: usize,
    win_start: usize,
    win_end: usize,
    buf: &mut Vec<u8>,
) {
    let win_len = win_end - win_start;
    buf.clear();
    buf.resize(win_len, 0);

    // Walk backward from `hint_idx` to find the first range that might overlap `win_start`.
    let mut idx = hint_idx;
    while idx > 0 && ranges[idx - 1].end > win_start {
        idx -= 1;
    }

    while idx < ranges.len() && ranges[idx].start < win_end {
        let r = &ranges[idx];
        let ov_start = r.start.max(win_start);
        let ov_end = r.end.min(win_end);
        if ov_start < ov_end {
            let dst = ov_start - win_start;
            buf[dst..dst + (ov_end - ov_start)].copy_from_slice(&ram[ov_start..ov_end]);
        }
        idx += 1;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn reference_combined(ram: &[u8], needles: &[String]) -> Vec<(String, usize)> {
        let mut dedup = Vec::new();
        for s in needles {
            if !dedup.contains(s) {
                dedup.push(s.clone());
            }
        }
        dedup
            .into_iter()
            .map(|n| {
                let latin1 = count_reference(ram, n.as_bytes());
                let utf16: Vec<u8> = n.encode_utf16().flat_map(|u| u.to_le_bytes()).collect();
                (n, latin1 + count_reference(ram, &utf16))
            })
            .collect()
    }

    #[test]
    fn empty_and_dedup_needles() {
        let ram = b"hello world hello";
        let needles = vec![
            "".to_string(),
            "hello".to_string(),
            "hello".to_string(),
            "".to_string(),
        ];
        let matcher = MultiMatcher::new(&needles);
        let got = matcher.scan_ranges(ram, std::slice::from_ref(&(0..ram.len())));
        assert_eq!(got, reference_combined(ram, &needles));
    }

    #[test]
    fn utf16le_trailing_zero_crosses_into_sparse_hole() {
        // Place UTF-16LE "AB" = [b'A', 0, b'B', 0] so the final 0 byte sits in a hole.
        let mut ram = vec![0u8; 8192];
        ram[4093] = b'A';
        ram[4094] = 0;
        ram[4095] = b'B';
        // Byte 4096 is in the sparse hole [4096..8192) and is 0!
        let needles = vec!["AB".to_string(), "B".to_string()];
        let matcher = MultiMatcher::new(&needles);
        let got = matcher.scan_ranges(&ram, std::slice::from_ref(&(0..4096)));
        assert_eq!(got, reference_combined(&ram, &needles));
        // "AB" appears once as UTF-16LE; "B" appears once as Latin-1 and once as UTF-16LE.
        assert_eq!(got[0].1, 1);
        assert_eq!(got[1].1, 2);
    }

    #[test]
    fn all_zero_needles_across_holes() {
        let mut ram = vec![0u8; 10_000];
        ram[100] = 1;
        ram[5000] = 2;
        ram[5003] = 3;
        let ranges = vec![96..112, 4992..5008];
        let needles = vec![
            "\0".to_string(),
            "\0\0".to_string(),
            "\0\0\0".to_string(),
            "\0\0\0\0".to_string(),
        ];
        let matcher = MultiMatcher::new(&needles);
        let got = matcher.scan_ranges(&ram, &ranges);
        assert_eq!(got, reference_combined(&ram, &needles));
    }

    #[test]
    fn leading_zero_needle_starts_in_hole() {
        let mut ram = vec![0u8; 8192];
        ram[4096] = b'X';
        ram[4097] = b'Y';
        let needles = vec!["\0XY".to_string(), "\0\0XY".to_string()];
        let matcher = MultiMatcher::new(&needles);
        let got = matcher.scan_ranges(&ram, std::slice::from_ref(&(4096..4112)));
        assert_eq!(got, reference_combined(&ram, &needles));
        assert_eq!(got[0].1, 1);
        assert_eq!(got[1].1, 1);
    }

    #[test]
    fn swar_matches_simd_and_reference() {
        let mut ram = vec![0u8; 1024];
        ram[10..26].copy_from_slice(b"4242424242424242");
        ram[500..506].copy_from_slice(b"aaaaaa");
        let needles = vec!["4242".to_string(), "aa".to_string()];
        let matcher = MultiMatcher::new(&needles);
        let mut counts = vec![0usize; 2];
        if let Prefilter::Small(bytes, count) = matcher.prefilter {
            matcher.scan_small_swar(&ram, 0, ram.len(), ram.len(), (bytes, count), &mut counts);
        }
        let expected = reference_combined(&ram, &needles);
        assert_eq!(counts[0], expected[0].1);
        assert_eq!(counts[1], expected[1].1);
    }

    #[test]
    fn merge_ranges_coalesces_and_clamps() {
        let a = vec![10..20, 30..40, 100..200];
        let b = vec![15..30, 35..50, 190..250];
        assert_eq!(merge_ranges(&a, &b, 210), vec![10..50, 100..210]);
    }

    fn encode_utf16le(s: &str) -> Vec<u8> {
        s.encode_utf16().flat_map(|u| u.to_le_bytes()).collect()
    }

    #[test]
    fn matches_reference_on_empty_overlapping_and_multi_needle_sets() {
        let mut ram = vec![0u8; 64 * 1024];
        ram[10..26].copy_from_slice(b"4242424242424242");
        let u16_card = encode_utf16le("4242424242424242");
        ram[1000..1000 + u16_card.len()].copy_from_slice(&u16_card);
        ram[2000..2010].copy_from_slice(b"aaaaaaaaaa");
        ram[3000..3009].copy_from_slice(b"ababababa");
        ram[4000..4000 + "€42".len()].copy_from_slice("€42".as_bytes());
        let u16_euro = encode_utf16le("€42");
        ram[5000..5000 + u16_euro.len()].copy_from_slice(&u16_euro);
        ram[12000..12006].copy_from_slice(b"secret");
        ram[20000..20005].copy_from_slice(b"token");
        ram[30000..30008].copy_from_slice(b"password");
        ram[40000..40006].copy_from_slice(b"cvv999");

        // Test 1, 2, 3, 4 (Small prefilter) and >4 (Table prefilter) distinct anchor bytes.
        let needle_sets: Vec<Vec<String>> = vec![
            vec!["".into()],
            vec!["4242424242424242".into()],
            vec!["4242".into(), "aa".into()],
            vec!["4242".into(), "aa".into(), "aba".into()],
            vec!["4242".into(), "aa".into(), "aba".into(), "secret".into()],
            vec![
                "".into(),
                "4242424242424242".into(),
                "4242".into(),
                "aa".into(),
                "aba".into(),
                "€42".into(),
                "secret".into(),
                "token".into(),
                "password".into(),
                "cvv999".into(),
                "secret".into(), // duplicate
                "not-present".into(),
            ],
        ];

        let ranges = vec![
            0..6000,
            11000..13000,
            19000..21000,
            29000..31000,
            39000..41000,
        ];
        for needles in needle_sets {
            let matcher = MultiMatcher::new(&needles);
            assert_eq!(
                matcher.scan_ranges(&ram, &ranges),
                reference_combined(&ram, &needles)
            );
        }
    }

    #[test]
    fn matches_reference_on_all_zero_and_leading_zero_and_utf16_boundary_needles() {
        let mut ram = vec![0u8; 32 * 1024];

        // UTF-16LE "42" = [b'4', 0, b'2', 0]; place last byte (0) in the hole starting at 4096.
        ram[4093] = b'4';
        ram[4094] = 0;
        ram[4095] = b'2';

        // Leading-zero needle "\0\0XY" where the leading zeros sit in hole [4096..8192).
        ram[8192] = b'X';
        ram[8193] = b'Y';

        // Short-hole crossing: active [12000..12003), 2-byte zero hole [12003..12005), active [12005..12008).
        ram[12000..12003].copy_from_slice(b"ABC");
        ram[12005..12008].copy_from_slice(b"DEF");

        // Non-zero bytes inside another span to break zero runs.
        ram[20000] = 0x7f;
        ram[20002] = 0x7f;

        let ranges = vec![
            4080..4096,
            8192..8200,
            12000..12003,
            12005..12008,
            19990..20010,
        ];
        let needles: Vec<String> = vec![
            "42".into(),
            "2".into(),
            "\0XY".into(),
            "\0\0XY".into(),
            "ABC\0\0DEF".into(),
            "\0".into(),
            "\0\0".into(),
            "\0\0\0".into(),
            "\0\0\0\0".into(),
        ];

        let matcher = MultiMatcher::new(&needles);
        assert_eq!(
            matcher.scan_ranges(&ram, &ranges),
            reference_combined(&ram, &needles)
        );
    }

    #[test]
    fn matches_reference_on_parallel_multi_megabyte_buffer() {
        let size = 4 * 1024 * 1024;
        let mut ram = vec![0u8; size];
        let needle_a = "4242424242424242";
        let needle_b = "secret-key-99";
        let u16_a = encode_utf16le(needle_a);
        let u16_b = encode_utf16le(needle_b);

        for &off in &[100, 65530, 262140, 524280, 1_048_570, 2_097_145, 3_500_000] {
            ram[off..off + needle_a.len()].copy_from_slice(needle_a.as_bytes());
        }
        for &off in &[500, 1_048_560, 2_097_100, 4_000_000] {
            ram[off..off + u16_a.len()].copy_from_slice(&u16_a);
        }
        for &off in &[1024, 700_000, 3_000_000] {
            ram[off..off + needle_b.len()].copy_from_slice(needle_b.as_bytes());
        }
        ram[3_900_000..3_900_000 + u16_b.len()].copy_from_slice(&u16_b);

        let needles = vec![
            needle_a.to_string(),
            needle_b.to_string(),
            "\0\0".to_string(),
            "\0secret".to_string(),
        ];
        let matcher = MultiMatcher::new(&needles);
        assert_eq!(
            matcher.scan_ranges(&ram, std::slice::from_ref(&(0..size))),
            reference_combined(&ram, &needles)
        );

        let many_needles: Vec<String> = vec![
            needle_a.into(),
            needle_b.into(),
            "alpha".into(),
            "bravo".into(),
            "charlie".into(),
            "delta".into(),
            "echo".into(),
        ];
        let many_matcher = MultiMatcher::new(&many_needles);
        assert_eq!(
            many_matcher.scan_ranges(&ram, std::slice::from_ref(&(0..size))),
            reference_combined(&ram, &many_needles)
        );
    }

    mod mmap_helpers {
        use std::ffi::c_void;
        use std::fs::File;
        use std::os::fd::AsRawFd;
        use std::path::PathBuf;

        const PROT_RW: i32 = 0x1 | 0x2;
        const MAP_PRIVATE: i32 = 0x02;

        unsafe extern "C" {
            fn mmap(
                addr: *mut c_void,
                len: usize,
                prot: i32,
                flags: i32,
                fd: i32,
                off: i64,
            ) -> *mut c_void;
            fn munmap(addr: *mut c_void, len: usize) -> i32;
        }

        pub struct MmapGuard {
            pub ptr: *mut u8,
            pub len: usize,
        }

        impl MmapGuard {
            pub fn map_private(file: &File, len: usize) -> Self {
                let p = unsafe {
                    mmap(
                        std::ptr::null_mut(),
                        len,
                        PROT_RW,
                        MAP_PRIVATE,
                        file.as_raw_fd(),
                        0,
                    )
                };
                assert!(
                    p as isize != -1,
                    "mmap failed: {}",
                    std::io::Error::last_os_error()
                );
                Self { ptr: p.cast(), len }
            }
        }

        impl Drop for MmapGuard {
            fn drop(&mut self) {
                unsafe {
                    munmap(self.ptr.cast(), self.len);
                }
            }
        }

        pub struct TempFile {
            pub path: PathBuf,
        }

        impl TempFile {
            pub fn new(tag: &str) -> Self {
                let pid = std::process::id();
                let tid: String = format!("{:?}", std::thread::current().id())
                    .chars()
                    .filter(|c| c.is_ascii_alphanumeric())
                    .collect();
                let path =
                    std::env::temp_dir().join(format!("glimpse-memscan-{tag}-{pid}-{tid}.raw"));
                Self { path }
            }
        }

        impl Drop for TempFile {
            fn drop(&mut self) {
                let _ = std::fs::remove_file(&self.path);
            }
        }
    }

    #[test]
    fn sparse_mmap_does_not_fault_holes_and_finds_guest_written_pages() {
        use mmap_helpers::{MmapGuard, TempFile};
        use std::fs::OpenOptions;
        use std::os::unix::fs::FileExt;

        const CHUNK: usize = 0x4000;
        const TOTAL: usize = 64 << 20;

        let tmp = TempFile::new("sparse-regression");
        let f = OpenOptions::new()
            .read(true)
            .write(true)
            .create(true)
            .truncate(true)
            .open(&tmp.path)
            .expect("create sparse file");
        f.set_len(TOTAL as u64).expect("set_len");

        let secret = "4242424242424242";
        let u16_secret = encode_utf16le(secret);

        let mut chunk0 = vec![0u8; CHUNK];
        chunk0[128..128 + secret.len()].copy_from_slice(secret.as_bytes());
        f.write_all_at(&chunk0, (1 << 20) as u64)
            .expect("write chunk0");

        // Place UTF-16LE secret so its trailing 0x00 byte crosses into the sparse hole after chunk1.
        let mut chunk1 = vec![0u8; CHUNK];
        let cross_off = CHUNK - (u16_secret.len() - 1);
        chunk1[cross_off..CHUNK].copy_from_slice(&u16_secret[..u16_secret.len() - 1]);
        f.write_all_at(&chunk1, (16 << 20) as u64)
            .expect("write chunk1");
        f.sync_all().expect("sync_all");

        let extents = file_data_extents_path(&tmp.path, TOTAL).expect("SEEK_DATA/SEEK_HOLE");
        let extent_bytes: usize = extents.iter().map(|r| r.len()).sum();
        assert!(
            extent_bytes <= 4 * CHUNK,
            "expected sparse file extents <= {} bytes, got {extent_bytes}",
            4 * CHUNK
        );

        let map = MmapGuard::map_private(&f, TOTAL);
        let ps = page_size();
        let matcher = MultiMatcher::new(&[secret.to_string(), "\0\0\0\0".to_string()]);

        // 1. Before any guest writes: scanning the sparse snapshot must not fault any hole pages.
        let res_before_clean = resident_page_count(map.ptr, TOTAL).expect("mincore before clean");
        let clean_hits = unsafe { matcher.scan_memory(map.ptr, TOTAL, Some(&extents)) };
        let res_after_clean = resident_page_count(map.ptr, TOTAL).expect("mincore after clean");
        assert_eq!(clean_hits[0].0, secret);
        assert_eq!(clean_hits[0].1, 2); // 1 Latin-1 in chunk0 + 1 UTF-16LE crossing into hole after chunk1
        let max_extent_pages = extents
            .iter()
            .map(|r| r.len().div_ceil(ps) + 1)
            .sum::<usize>();
        assert!(
            res_after_clean <= res_before_clean + max_extent_pages,
            "scanner faulted sparse hole pages: before={res_before_clean}, after={res_after_clean}, max_extent_pages={max_extent_pages}"
        );

        // 2. Simulate guest writing a secret into a page inside a sparse hole (32 MiB offset).
        let guest_write_off = 32 << 20;
        unsafe {
            let dst = std::slice::from_raw_parts_mut(map.ptr.add(guest_write_off), secret.len());
            dst.copy_from_slice(secret.as_bytes());
        }

        let hits = unsafe { matcher.scan_memory(map.ptr, TOTAL, Some(&extents)) };
        // 1 (Latin-1 in chunk0) + 1 (UTF-16LE crossing into hole after chunk1) + 1 (guest COW write) = 3.
        assert_eq!(hits[0].0, secret);
        assert_eq!(hits[0].1, 3);
        assert!(
            hits[1].1 > (TOTAL - 3 * CHUNK),
            "all-zero needle should count skipped holes"
        );

        // Sparse hole regions outside extents and guest write must remain completely unmapped/non-resident.
        assert_eq!(resident_page_count(map.ptr, 1 << 20).unwrap(), 0);
        assert_eq!(
            resident_page_count(unsafe { map.ptr.add(2 << 20) }, 14 << 20).unwrap(),
            0
        );
        assert_eq!(
            resident_page_count(unsafe { map.ptr.add(48 << 20) }, 16 << 20).unwrap(),
            0
        );

        // Verify fallback path (snapshot_extents = None) returns identical counts.
        let fallback_hits = unsafe { matcher.scan_memory(map.ptr, TOTAL, None) };
        assert_eq!(hits, fallback_hits);
    }

    #[test]
    fn file_data_extents_handles_all_hole_file() {
        use mmap_helpers::{MmapGuard, TempFile};
        use std::fs::OpenOptions;

        let tmp = TempFile::new("all-hole");
        let f = OpenOptions::new()
            .read(true)
            .write(true)
            .create(true)
            .truncate(true)
            .open(&tmp.path)
            .expect("create");
        f.set_len(1 << 20).expect("set_len");
        let extents = file_data_extents(f.as_raw_fd(), 1 << 20).expect("extents");
        assert!(extents.is_empty());

        let map = MmapGuard::map_private(&f, 1 << 20);
        assert!(
            resident_ranges(map.ptr, 1 << 20)
                .expect("mincore")
                .is_empty()
        );

        let matcher = MultiMatcher::new(&["secret".into(), "\0\0".into()]);
        let hits = unsafe { matcher.scan_memory(map.ptr, 1 << 20, Some(&extents)) };
        assert_eq!(hits[0].1, 0);
        // "\0\0" matches Latin-1 [0,0] ((1<<20)-1 times) + UTF-16LE [0,0,0,0] ((1<<20)-3 times).
        assert_eq!(hits[1].1, ((1 << 20) - 1) + ((1 << 20) - 3));
        assert_eq!(resident_page_count(map.ptr, 1 << 20).unwrap(), 0);
    }

    /// Reproduces the 2 GiB sparse MAP_PRIVATE benchmark with 47,796 non-zero 16 KiB chunks
    /// (matching the 11,879.9 ms baseline) and measures before vs after wall-clock latency.
    ///
    /// Run with:
    ///   cargo test --release --lib bench_2gib_sparse -- --ignored --nocapture
    #[test]
    #[ignore]
    fn bench_2gib_sparse() {
        use mmap_helpers::{MmapGuard, TempFile};
        use std::fs::OpenOptions;
        use std::os::unix::fs::FileExt;
        use std::time::Instant;

        const RAM_SIZE: usize = 2048 << 20;
        const CHUNK: usize = 0x4000;
        const NONZERO_CHUNKS: usize = 47_796;

        let tmp = TempFile::new("bench-2gib");
        let f = OpenOptions::new()
            .read(true)
            .write(true)
            .create(true)
            .truncate(true)
            .open(&tmp.path)
            .expect("create 2 GiB sparse file");
        f.set_len(RAM_SIZE as u64).expect("set_len 2 GiB");

        let secret = "4242424242424242";
        let u16_secret = encode_utf16le(secret);

        let mut chunk_buf = vec![0x5Au8; CHUNK];
        for (idx, byte) in chunk_buf.iter_mut().enumerate() {
            *byte = ((idx * 31 + 7) & 0xff) as u8;
        }
        let total_chunks = RAM_SIZE / CHUNK;
        let step = total_chunks / NONZERO_CHUNKS;
        for i in 0..NONZERO_CHUNKS {
            let chunk_idx = i * step;
            let off = (chunk_idx * CHUNK) as u64;
            if i == 1000 {
                let mut special = chunk_buf.clone();
                special[64..64 + secret.len()].copy_from_slice(secret.as_bytes());
                f.write_all_at(&special, off).expect("write special latin1");
            } else if i == 25_000 {
                let mut special = chunk_buf.clone();
                special[128..128 + u16_secret.len()].copy_from_slice(&u16_secret);
                f.write_all_at(&special, off).expect("write special utf16");
            } else {
                f.write_all_at(&chunk_buf, off).expect("write chunk");
            }
        }
        f.sync_all().expect("sync_all");

        // 1. AFTER (1 needle): SEEK_DATA/SEEK_HOLE once + mincore + MultiMatcher single pass.
        // Run BEFORE the full-file baseline so the baseline does not fault sparse holes into page cache.
        let t_ext = Instant::now();
        let extents = file_data_extents_path(&tmp.path, RAM_SIZE).expect("file_data_extents");
        let ext_ms = t_ext.elapsed().as_secs_f64() * 1e3;
        let extent_bytes: usize = extents.iter().map(|r| r.len()).sum();
        println!(
            "SEEK_DATA/SEEK_HOLE: {} extents, {:.1} MiB active ({:.1} ms)",
            extents.len(),
            extent_bytes as f64 / (1024.0 * 1024.0),
            ext_ms
        );

        let after_1_ms;
        let after_1_hits;
        {
            let map = MmapGuard::map_private(&f, RAM_SIZE);
            let ps = page_size();
            let res_before = resident_page_count(map.ptr, RAM_SIZE).expect("mincore before");
            let matcher = MultiMatcher::new(&[secret.to_string()]);
            let t0 = Instant::now();
            let hits = unsafe { matcher.scan_memory(map.ptr, RAM_SIZE, Some(&extents)) };
            after_1_ms = t0.elapsed().as_secs_f64() * 1e3;
            let res_after = resident_page_count(map.ptr, RAM_SIZE).expect("mincore after");
            let max_extent_pages = extents.iter().map(|r| r.len().div_ceil(ps)).sum::<usize>();
            after_1_hits = hits[0].1;
            println!(
                "AFTER  (1 needle): {after_1_ms:.1} ms, hits={after_1_hits}, resident_pages before={res_before} after={res_after} (extent_pages={max_extent_pages}, total_pages={})",
                RAM_SIZE / ps
            );
            assert!(
                res_after <= res_before + max_extent_pages + 16,
                "sparse holes were faulted: before={res_before}, after={res_after}"
            );
            assert!(
                res_after < (RAM_SIZE / ps) / 2,
                "residency should stay well below 50% of 2 GiB"
            );
        }

        // 2. AFTER (5 needles): verifies scan time stays nearly constant as needle count grows.
        let after_5_ms;
        {
            let map = MmapGuard::map_private(&f, RAM_SIZE);
            let needles = vec![
                secret.to_string(),
                "sk_live_999999999999".to_string(),
                "Bearer eyJhbGciOiJI".to_string(),
                "password12345678".to_string(),
                "ssn-123-45-6789".to_string(),
            ];
            let matcher = MultiMatcher::new(&needles);
            let t0 = Instant::now();
            let hits = unsafe { matcher.scan_memory(map.ptr, RAM_SIZE, Some(&extents)) };
            after_5_ms = t0.elapsed().as_secs_f64() * 1e3;
            println!(
                "AFTER  (5 needles): {after_5_ms:.1} ms, card_hits={}",
                hits[0].1
            );
            assert_eq!(hits[0].1, after_1_hits);
        }

        // 3. BEFORE: Reference scalar count on full 2 GiB MAP_PRIVATE (Latin-1 + UTF-16LE).
        let baseline_hits;
        let baseline_ms;
        {
            let map = MmapGuard::map_private(&f, RAM_SIZE);
            let ram = unsafe { std::slice::from_raw_parts(map.ptr, RAM_SIZE) };
            let t0 = Instant::now();
            let l1 = count_reference(ram, secret.as_bytes());
            let t_l1 = t0.elapsed().as_secs_f64() * 1e3;
            let u16 = count_reference(ram, &u16_secret);
            let t_total = t0.elapsed().as_secs_f64() * 1e3;
            baseline_hits = l1 + u16;
            baseline_ms = t_total;
            println!(
                "BEFORE (reference 2 GiB full scan, 1 needle): total={t_total:.1} ms (latin1={t_l1:.1} ms, utf16={:.1} ms), hits={baseline_hits}",
                t_total - t_l1
            );
        }

        assert_eq!(after_1_hits, baseline_hits);
        let speedup = baseline_ms / after_1_ms;
        println!(
            "SPEEDUP (1 needle): {speedup:.1}x (baseline {baseline_ms:.1} ms -> {after_1_ms:.1} ms)"
        );
        println!(
            "SPEEDUP (5 needles vs 5x baseline): {:.1}x",
            (baseline_ms * 5.0) / after_5_ms
        );
        assert!(
            speedup >= 20.0,
            "expected at least 20x speedup in release mode, got {speedup:.1}x"
        );
        assert!(
            after_1_ms < 200.0,
            "expected < 200 ms per branch in release mode, got {after_1_ms:.1} ms"
        );
    }
}
