use std::collections::{BTreeMap, BTreeSet};
use std::fs::File;
use std::os::fd::AsRawFd;
use std::os::unix::fs::FileExt;

mod unix {
    unsafe extern "C" {
        pub fn lseek(fd: i32, offset: i64, whence: i32) -> i64;
    }

    #[cfg(target_os = "macos")]
    pub const SEEK_HOLE: i32 = 3;
    #[cfg(target_os = "macos")]
    pub const SEEK_DATA: i32 = 4;

    #[cfg(not(target_os = "macos"))]
    pub const SEEK_DATA: i32 = 3;
    #[cfg(not(target_os = "macos"))]
    pub const SEEK_HOLE: i32 = 4;

    pub const ENXIO: i32 = 6;
}

const STREAM_BLOCK_BYTES: usize = 4 << 20;

const SWAR_LO: u64 = 0x0101_0101_0101_0101;
const SWAR_HI: u64 = 0x8080_8080_8080_8080;

#[inline(always)]
fn has_byte(word: u64, splat: u64) -> u64 {
    let x = word ^ splat;
    x.wrapping_sub(SWAR_LO) & !x & SWAR_HI
}

enum Dispatch {
    Single(u8, u64),
    Few(usize, [u64; 4]),
    Table(Box<[bool; 256]>),
}

struct Matcher {
    patterns: Vec<Vec<u8>>,
    by_first: [Vec<usize>; 256],
    dispatch: Dispatch,
    max_len: usize,
}

impl Matcher {
    fn new(patterns: Vec<Vec<u8>>) -> Self {
        let mut by_first: [Vec<usize>; 256] = std::array::from_fn(|_| Vec::new());
        let mut has_first = [false; 256];
        let mut unique = Vec::new();
        let mut max_len = 0;
        for (idx, pat) in patterns.iter().enumerate() {
            debug_assert!(!pat.is_empty());
            max_len = max_len.max(pat.len());
            let b0 = pat[0];
            if !has_first[b0 as usize] {
                has_first[b0 as usize] = true;
                unique.push(b0);
            }
            by_first[b0 as usize].push(idx);
        }
        let dispatch = match unique.len() {
            1 => {
                let b0 = unique[0];
                Dispatch::Single(b0, u64::from_le_bytes([b0; 8]))
            }
            2..=4 => {
                let mut splats = [0u64; 4];
                for (i, &b) in unique.iter().enumerate() {
                    splats[i] = u64::from_le_bytes([b; 8]);
                }
                Dispatch::Few(unique.len(), splats)
            }
            _ => Dispatch::Table(Box::new(has_first)),
        };
        Matcher {
            patterns,
            by_first,
            dispatch,
            max_len,
        }
    }

    #[inline(always)]
    fn check_at(
        &self,
        buf: &[u8],
        local_pos: usize,
        buf_start_byte: usize,
        ram_size: usize,
        on_match: &mut impl FnMut(usize, usize, usize),
    ) {
        let b = buf[local_pos];
        let tail = &buf[local_pos..];
        let pos = buf_start_byte + local_pos;
        for &pi in &self.by_first[b as usize] {
            let pat = &self.patterns[pi];
            if pos + pat.len() <= ram_size && tail.starts_with(pat) {
                on_match(pi, pos, pat.len());
            }
        }
    }

    /// Scan `buf` (representing guest bytes `[buf_start_byte .. buf_start_byte + buf.len())`)
    /// for all matches whose starting byte `pos` lies in `[count_start_byte, count_end_byte)`.
    fn scan_window(
        &self,
        buf: &[u8],
        buf_start_byte: usize,
        count_start_byte: usize,
        count_end_byte: usize,
        ram_size: usize,
        mut on_match: impl FnMut(usize, usize, usize),
    ) {
        if self.patterns.is_empty() {
            return;
        }
        let rel_start = count_start_byte.saturating_sub(buf_start_byte);
        let rel_end = count_end_byte.saturating_sub(buf_start_byte).min(buf.len());
        if rel_start >= rel_end {
            return;
        }
        match self.dispatch {
            Dispatch::Single(b0, splat) => {
                let mut i = rel_start;
                while i + 8 <= rel_end {
                    let word = u64::from_le_bytes(buf[i..i + 8].try_into().unwrap());
                    let mut m = has_byte(word, splat);
                    while m != 0 {
                        let lane = (m.trailing_zeros() as usize) >> 3;
                        let at = i + lane;
                        if buf[at] == b0 {
                            self.check_at(buf, at, buf_start_byte, ram_size, &mut on_match);
                        }
                        m &= m - 1;
                    }
                    i += 8;
                }
                while i < rel_end {
                    if buf[i] == b0 {
                        self.check_at(buf, i, buf_start_byte, ram_size, &mut on_match);
                    }
                    i += 1;
                }
            }
            Dispatch::Few(n, splats) => {
                let mut i = rel_start;
                while i + 8 <= rel_end {
                    let word = u64::from_le_bytes(buf[i..i + 8].try_into().unwrap());
                    let mut m = has_byte(word, splats[0]) | has_byte(word, splats[1]);
                    if n >= 3 {
                        m |= has_byte(word, splats[2]);
                    }
                    if n == 4 {
                        m |= has_byte(word, splats[3]);
                    }
                    while m != 0 {
                        let lane = (m.trailing_zeros() as usize) >> 3;
                        let at = i + lane;
                        if !self.by_first[buf[at] as usize].is_empty() {
                            self.check_at(buf, at, buf_start_byte, ram_size, &mut on_match);
                        }
                        m &= m - 1;
                    }
                    i += 8;
                }
                while i < rel_end {
                    if !self.by_first[buf[i] as usize].is_empty() {
                        self.check_at(buf, i, buf_start_byte, ram_size, &mut on_match);
                    }
                    i += 1;
                }
            }
            Dispatch::Table(ref has_first) => {
                for i in rel_start..rel_end {
                    if has_first[buf[i] as usize] {
                        self.check_at(buf, i, buf_start_byte, ram_size, &mut on_match);
                    }
                }
            }
        }
    }
}

struct PatternIndex {
    all_zero: bool,
    baseline_total: usize,
    interior: Vec<u16>,
    boundary: Vec<u16>,
}

pub struct SnapshotIndex {
    ram_size: usize,
    chunk_size: usize,
    num_chunks: usize,
    /// 1 bit per chunk: set if the chunk is backed by a data extent in `mem.raw` (not a sparse hole).
    data_bitmap: Vec<u64>,
    matcher: Matcher,
    patterns: Vec<PatternIndex>,
    /// Maps each needle string to `(latin1_pattern_idx, utf16le_pattern_idx)`.
    needle_map: BTreeMap<String, (Option<usize>, Option<usize>)>,
}

fn set_bit(bitmap: &mut [u64], idx: usize) {
    bitmap[idx / 64] |= 1u64 << (idx % 64);
}

fn get_bit(bitmap: &[u64], idx: usize) -> bool {
    let word = idx / 64;
    word < bitmap.len() && (bitmap[word] & (1u64 << (idx % 64))) != 0
}

/// Discover non-hole chunk ranges `[c_start, c_end)` in `file` via `SEEK_DATA`/`SEEK_HOLE`.
pub fn find_data_extents(file: &File, ram_size: usize, chunk_size: usize) -> Vec<(usize, usize)> {
    assert!(chunk_size > 0 && ram_size.is_multiple_of(chunk_size));
    let num_chunks = ram_size / chunk_size;
    let fd = file.as_raw_fd();
    let mut extents: Vec<(usize, usize)> = Vec::new();
    let mut off: i64 = 0;
    while (off as usize) < ram_size {
        let data = unsafe { unix::lseek(fd, off, unix::SEEK_DATA) };
        if data < 0 {
            if std::io::Error::last_os_error().raw_os_error() == Some(unix::ENXIO) {
                break;
            }
            return vec![(0, num_chunks)];
        }
        let data_u = (data as usize).min(ram_size);
        if data_u >= ram_size {
            break;
        }
        let hole = unsafe { unix::lseek(fd, data, unix::SEEK_HOLE) };
        let hole_u = if hole < 0 {
            ram_size
        } else {
            (hole as usize).min(ram_size)
        };
        if hole_u <= data_u {
            break;
        }
        let c_start = data_u / chunk_size;
        let c_end = hole_u.div_ceil(chunk_size).min(num_chunks);
        if let Some(last) = extents.last_mut()
            && c_start <= last.1
        {
            last.1 = last.1.max(c_end);
        } else {
            extents.push((c_start, c_end));
        }
        off = (c_end * chunk_size) as i64;
    }
    extents
}

fn merge_ranges_with_gap(ranges: &[(usize, usize)], min_gap: usize) -> Vec<(usize, usize)> {
    let mut out: Vec<(usize, usize)> = Vec::new();
    for &(s, e) in ranges {
        if let Some(last) = out.last_mut()
            && s <= last.1.saturating_add(min_gap)
        {
            last.1 = last.1.max(e);
        } else {
            out.push((s, e));
        }
    }
    out
}

fn dirty_runs(bitmap: &[u64], num_chunks: usize) -> Vec<(usize, usize)> {
    let mut runs: Vec<(usize, usize)> = Vec::new();
    let mut run_start: Option<usize> = None;
    for (wi, &word) in bitmap.iter().enumerate() {
        let base = wi * 64;
        if base >= num_chunks {
            break;
        }
        let limit = (num_chunks - base).min(64);
        let mut w = if limit < 64 {
            word & ((1u64 << limit) - 1)
        } else {
            word
        };
        if w == 0 {
            if let Some(s) = run_start.take() {
                runs.push((s, base));
            }
            continue;
        }
        if limit == 64 && w == u64::MAX {
            if run_start.is_none() {
                run_start = Some(base);
            }
            continue;
        }
        if run_start.is_some() && (w & 1) == 0 {
            runs.push((run_start.take().unwrap(), base));
        }
        while w != 0 {
            let bit = w.trailing_zeros() as usize;
            let ones = (w >> bit).trailing_ones() as usize;
            let start = run_start.take().unwrap_or(base + bit);
            let end = base + bit + ones;
            if bit + ones == limit {
                run_start = Some(start);
                break;
            }
            runs.push((start, end));
            w &= !(((1u64 << ones) - 1) << bit);
        }
    }
    if let Some(s) = run_start {
        runs.push((s, num_chunks));
    }
    runs
}

impl SnapshotIndex {
    pub fn build(file: &File, ram_size: usize, chunk_size: usize, needles: &[String]) -> Self {
        assert!(
            chunk_size > 0
                && chunk_size <= u16::MAX as usize
                && ram_size.is_multiple_of(chunk_size)
        );
        let num_chunks = ram_size / chunk_size;

        let mut unique_needles = BTreeSet::new();
        for n in needles {
            unique_needles.insert(n.clone());
        }

        let mut pattern_bytes: Vec<Vec<u8>> = Vec::new();
        let mut pat_dedup: BTreeMap<Vec<u8>, usize> = BTreeMap::new();
        let mut needle_map: BTreeMap<String, (Option<usize>, Option<usize>)> = BTreeMap::new();

        let mut intern = |bytes: Vec<u8>| -> Option<usize> {
            if bytes.is_empty() {
                return None;
            }
            if let Some(&idx) = pat_dedup.get(&bytes) {
                return Some(idx);
            }
            let idx = pattern_bytes.len();
            pat_dedup.insert(bytes.clone(), idx);
            pattern_bytes.push(bytes);
            Some(idx)
        };

        for s in unique_needles {
            let latin1 = intern(s.as_bytes().to_vec());
            let utf16_bytes: Vec<u8> = s.encode_utf16().flat_map(|u| u.to_le_bytes()).collect();
            let utf16 = intern(utf16_bytes);
            needle_map.insert(s, (latin1, utf16));
        }

        let matcher = Matcher::new(pattern_bytes);
        let mut patterns: Vec<PatternIndex> = matcher
            .patterns
            .iter()
            .map(|p| PatternIndex {
                all_zero: p.iter().all(|&b| b == 0),
                baseline_total: 0,
                interior: vec![0u16; num_chunks],
                boundary: vec![0u16; num_chunks],
            })
            .collect();

        let mut data_bitmap = vec![0u64; num_chunks.div_ceil(64)];

        if patterns.is_empty() {
            return SnapshotIndex {
                ram_size,
                chunk_size,
                num_chunks,
                data_bitmap,
                matcher,
                patterns,
                needle_map,
            };
        }

        let raw_extents = find_data_extents(file, ram_size, chunk_size);
        for &(s, e) in &raw_extents {
            for c in s..e {
                set_bit(&mut data_bitmap, c);
            }
        }

        let max_len = matcher.max_len;
        let overlap = max_len.saturating_sub(1);
        let lookback_chunks = overlap.div_ceil(chunk_size);
        // Merge extents whose gap is smaller than `lookback_chunks` so left/right virtual zero
        // padding never overlaps across two separate extents.
        let min_gap = lookback_chunks.saturating_sub(1);
        let merged_extents = merge_ranges_with_gap(&raw_extents, min_gap);

        let mut scanned_bitmap = vec![0u64; num_chunks.div_ceil(64)];
        for &(s, e) in &merged_extents {
            for c in s..e {
                set_bit(&mut scanned_bitmap, c);
            }
        }

        // Stream each merged extent in blocks with virtual zero padding on hole boundaries.
        let block_bytes = STREAM_BLOCK_BYTES.max(chunk_size);
        let mut buf: Vec<u8> = Vec::with_capacity(overlap + block_bytes + overlap);

        for &(e_start, e_end) in &merged_extents {
            let ext_start_byte = e_start * chunk_size;
            let ext_end_byte = e_end * chunk_size;
            let pad_left = if e_start > 0 {
                overlap.min(ext_start_byte)
            } else {
                0
            };
            let pad_right = if e_end < num_chunks {
                overlap.min(ram_size - ext_end_byte)
            } else {
                0
            };

            buf.clear();
            buf.resize(pad_left, 0u8);
            let mut buf_start = ext_start_byte - pad_left;
            let mut count_start = buf_start;
            let mut file_off = ext_start_byte;

            while file_off < ext_end_byte {
                let to_read = (ext_end_byte - file_off).min(block_bytes);
                let old_len = buf.len();
                buf.resize(old_len + to_read, 0u8);
                file.read_exact_at(&mut buf[old_len..old_len + to_read], file_off as u64)
                    .expect("read mem.raw extent");
                file_off += to_read;

                let is_last = file_off == ext_end_byte;
                if is_last && pad_right > 0 {
                    buf.resize(buf.len() + pad_right, 0u8);
                }

                let count_end = if is_last {
                    ext_end_byte
                } else {
                    (buf_start + buf.len()).saturating_sub(overlap)
                };

                matcher.scan_window(
                    &buf,
                    buf_start,
                    count_start,
                    count_end,
                    ram_size,
                    |pi, pos, pat_len| {
                        if pos < ext_start_byte {
                            // Only count left-padding matches that cross from the hole into `e_start`.
                            if pos + pat_len > ext_start_byte {
                                let c = pos / chunk_size;
                                patterns[pi].boundary[c] += 1;
                            }
                        } else {
                            let c = pos / chunk_size;
                            if pos + pat_len <= (c + 1) * chunk_size {
                                patterns[pi].interior[c] += 1;
                            } else {
                                patterns[pi].boundary[c] += 1;
                            }
                        }
                    },
                );

                if !is_last {
                    let keep = (buf_start + buf.len()).saturating_sub(count_end);
                    let cur_len = buf.len();
                    buf.copy_within(cur_len - keep..cur_len, 0);
                    buf.truncate(keep);
                    buf_start = count_end;
                    count_start = count_end;
                }
            }
        }

        // Fill clean zero-hole chunks mathematically for any all-zero pattern.
        if patterns.iter().any(|p| p.all_zero) {
            // Precompute for each hole chunk `c` the byte offset of the next scanned extent (or `ram_size`).
            let mut next_scanned = ram_size;
            let mut next_scanned_byte = vec![ram_size; num_chunks];
            for c in (0..num_chunks).rev() {
                if get_bit(&scanned_bitmap, c) {
                    next_scanned = c * chunk_size;
                } else {
                    next_scanned_byte[c] = next_scanned;
                }
            }
            for (pi, pat_idx) in patterns.iter_mut().enumerate() {
                if !pat_idx.all_zero {
                    continue;
                }
                let pat_len = matcher.patterns[pi].len();
                let interior_val = if pat_len <= chunk_size {
                    (chunk_size - pat_len + 1) as u16
                } else {
                    0
                };
                for c in 0..num_chunks {
                    if get_bit(&scanned_bitmap, c) {
                        continue;
                    }
                    pat_idx.interior[c] = interior_val;
                    let c_start = c * chunk_size;
                    let c_end = c_start + chunk_size;
                    let hole_end = next_scanned_byte[c];
                    // Matches starting in `[c_start, c_end)` that cross `c_end` and stay strictly inside
                    // the zero hole (`pos + pat_len <= hole_end`). Matches crossing `hole_end` into a
                    // scanned extent were already counted by that extent's left-padding pass.
                    if hole_end >= pat_len {
                        let pos_lo = c_end.saturating_sub(pat_len - 1).max(c_start);
                        let pos_hi = (hole_end - pat_len + 1).min(c_end);
                        if pos_hi > pos_lo {
                            pat_idx.boundary[c] += (pos_hi - pos_lo) as u16;
                        }
                    }
                }
            }
        }

        for pat in &mut patterns {
            let mut total = 0usize;
            for c in 0..num_chunks {
                total += pat.interior[c] as usize + pat.boundary[c] as usize;
            }
            pat.baseline_total = total;
        }

        SnapshotIndex {
            ram_size,
            chunk_size,
            num_chunks,
            data_bitmap,
            matcher,
            patterns,
            needle_map,
        }
    }

    pub fn is_data_chunk(&self, chunk: usize) -> bool {
        get_bit(&self.data_bitmap, chunk)
    }

    /// Compute exact combined Latin-1 and UTF-16LE hit counts for `branch_needles` by scanning only
    /// the chunks marked in `dirty_bitmap` (plus adjacent boundary bytes, without touching clean
    /// sparse zero holes).
    ///
    /// # Safety
    /// `ram` must point to a readable `self.ram_size`-byte guest RAM mapping for the duration of
    /// this call (only dirty chunks and chunks marked in `self.data_bitmap` will be dereferenced).
    pub unsafe fn count_branch(
        &self,
        ram: *const u8,
        dirty_bitmap: &[u64],
        branch_needles: &[String],
    ) -> BTreeMap<String, usize> {
        let mut out = BTreeMap::new();
        if branch_needles.is_empty() {
            return out;
        }
        if self.patterns.is_empty() {
            for n in branch_needles {
                out.insert(n.clone(), 0);
            }
            return out;
        }

        let runs = dirty_runs(dirty_bitmap, self.num_chunks);
        if runs.is_empty() {
            for n in branch_needles {
                out.insert(n.clone(), self.needle_total(n, &[], &[]));
            }
            return out;
        }

        let num_pats = self.patterns.len();
        let mut removed = vec![0usize; num_pats];
        let mut added = vec![0usize; num_pats];
        let max_len = self.matcher.max_len;
        let overlap = max_len.saturating_sub(1);

        if max_len <= self.chunk_size + 1 {
            let mut scratch: Vec<u8> = Vec::new();
            for &(r_start, r_end) in &runs {
                for (pi, pat) in self.patterns.iter().enumerate() {
                    let mut rem = 0usize;
                    for c in r_start..r_end {
                        rem += pat.interior[c] as usize + pat.boundary[c] as usize;
                    }
                    if r_start > 0 {
                        rem += pat.boundary[r_start - 1] as usize;
                    }
                    removed[pi] += rem;
                }

                let run_start_byte = r_start * self.chunk_size;
                let run_end_byte = r_end * self.chunk_size;
                let pad_left = if r_start > 0 {
                    overlap.min(run_start_byte)
                } else {
                    0
                };
                let pad_right = if r_end < self.num_chunks {
                    overlap.min(self.ram_size - run_end_byte)
                } else {
                    0
                };

                let left_is_data = pad_left > 0 && self.is_data_chunk(r_start - 1);
                let right_is_data = pad_right > 0 && self.is_data_chunk(r_end);

                // 1. Main zero-copy scan over the dirty run (extending into adjacent clean data chunks).
                let main_start = if left_is_data {
                    run_start_byte - pad_left
                } else {
                    run_start_byte
                };
                let main_end = if right_is_data {
                    run_end_byte + pad_right
                } else {
                    run_end_byte
                };
                let main_slice = unsafe {
                    std::slice::from_raw_parts(ram.add(main_start), main_end - main_start)
                };
                self.matcher.scan_window(
                    main_slice,
                    main_start,
                    main_start,
                    run_end_byte,
                    self.ram_size,
                    |pi, pos, pat_len| {
                        if pos >= run_start_byte || pos + pat_len > run_start_byte {
                            added[pi] += 1;
                        }
                    },
                );

                // 2. If `r_start - 1` is a clean zero hole, synthesize left-boundary zeros without faulting it.
                if pad_left > 0 && !left_is_data {
                    let right_take = overlap.min(run_end_byte - run_start_byte);
                    scratch.clear();
                    scratch.resize(pad_left, 0u8);
                    let dirty_head =
                        unsafe { std::slice::from_raw_parts(ram.add(run_start_byte), right_take) };
                    scratch.extend_from_slice(dirty_head);
                    let s_start = run_start_byte - pad_left;
                    self.matcher.scan_window(
                        &scratch,
                        s_start,
                        s_start,
                        run_start_byte,
                        self.ram_size,
                        |pi, pos, pat_len| {
                            if pos + pat_len > run_start_byte {
                                added[pi] += 1;
                            }
                        },
                    );
                }

                // 3. If `r_end` is a clean zero hole, synthesize right-boundary zeros without faulting it.
                if pad_right > 0 && !right_is_data {
                    let left_take = overlap.min(run_end_byte - run_start_byte);
                    scratch.clear();
                    let dirty_tail = unsafe {
                        std::slice::from_raw_parts(ram.add(run_end_byte - left_take), left_take)
                    };
                    scratch.extend_from_slice(dirty_tail);
                    scratch.resize(left_take + pad_right, 0u8);
                    let s_start = run_end_byte - left_take;
                    self.matcher.scan_window(
                        &scratch,
                        s_start,
                        s_start,
                        run_end_byte,
                        self.ram_size,
                        |pi, pos, pat_len| {
                            if pos + pat_len > run_end_byte {
                                added[pi] += 1;
                            }
                        },
                    );
                }
            }
        } else {
            // General fallback for needles longer than `chunk_size + 1`: expand start by `lookback_chunks`,
            // merge overlapping intervals, and assemble without touching clean zero holes.
            let lookback_chunks = overlap.div_ceil(self.chunk_size);
            let expanded: Vec<(usize, usize)> = runs
                .iter()
                .map(|&(s, e)| (s.saturating_sub(lookback_chunks), e))
                .collect();
            let merged = merge_ranges_with_gap(&expanded, 0);
            let mut buf: Vec<u8> = Vec::new();
            for &(m_start, m_end) in &merged {
                for (pi, pat) in self.patterns.iter().enumerate() {
                    let mut rem = 0usize;
                    for c in m_start..m_end {
                        rem += pat.interior[c] as usize + pat.boundary[c] as usize;
                    }
                    removed[pi] += rem;
                }
                let start_byte = m_start * self.chunk_size;
                let end_byte = m_end * self.chunk_size;
                let tail_end = (end_byte + overlap).min(self.ram_size);
                let tail_chunks_end = tail_end.div_ceil(self.chunk_size);
                buf.clear();
                buf.reserve(tail_end - start_byte);
                for c in m_start..tail_chunks_end {
                    let c_start = c * self.chunk_size;
                    let c_end = (c_start + self.chunk_size).min(tail_end);
                    let len = c_end - c_start;
                    if get_bit(dirty_bitmap, c) || self.is_data_chunk(c) {
                        let s = unsafe { std::slice::from_raw_parts(ram.add(c_start), len) };
                        buf.extend_from_slice(s);
                    } else {
                        buf.resize(buf.len() + len, 0u8);
                    }
                }
                self.matcher.scan_window(
                    &buf,
                    start_byte,
                    start_byte,
                    end_byte,
                    self.ram_size,
                    |pi, _, _| {
                        added[pi] += 1;
                    },
                );
            }
        }

        for n in branch_needles {
            out.insert(n.clone(), self.needle_total(n, &removed, &added));
        }
        out
    }

    fn needle_total(&self, needle: &str, removed: &[usize], added: &[usize]) -> usize {
        let Some(&(p1, p2)) = self.needle_map.get(needle) else {
            return 0;
        };
        let eval = |opt: Option<usize>| match opt {
            None => 0,
            Some(pi) => {
                let base = self.patterns[pi].baseline_total;
                if removed.is_empty() {
                    base
                } else {
                    base - removed[pi] + added[pi]
                }
            }
        };
        eval(p1) + eval(p2)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Instant;

    fn ref_count(hay: &[u8], needle: &[u8]) -> usize {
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

    fn ref_combined(hay: &[u8], needle: &str) -> usize {
        let latin1 = ref_count(hay, needle.as_bytes());
        let utf16: Vec<u8> = needle
            .encode_utf16()
            .flat_map(|u| u.to_le_bytes())
            .collect();
        latin1 + ref_count(hay, &utf16)
    }

    fn temp_sparse_file(
        name: &str,
        size: usize,
        chunks: &[(usize, &[u8])],
        chunk_size: usize,
    ) -> (std::path::PathBuf, File) {
        let path =
            std::env::temp_dir().join(format!("glimpse-memscan-{}-{name}.raw", std::process::id()));
        let f = File::options()
            .read(true)
            .write(true)
            .create(true)
            .truncate(true)
            .open(&path)
            .unwrap();
        f.set_len(size as u64).unwrap();
        for &(c, data) in chunks {
            f.write_all_at(data, (c * chunk_size) as u64).unwrap();
        }
        (path, f)
    }

    fn make_dirty_bitmap(num_chunks: usize, dirty: &[usize]) -> Vec<u64> {
        let mut bm = vec![0u64; num_chunks.div_ceil(64)];
        for &c in dirty {
            set_bit(&mut bm, c);
        }
        bm
    }

    #[test]
    fn dirty_runs_extraction() {
        let bm = make_dirty_bitmap(200, &[0, 1, 2, 5, 63, 64, 65, 127, 128, 199]);
        assert_eq!(
            dirty_runs(&bm, 200),
            vec![(0, 3), (5, 6), (63, 66), (127, 129), (199, 200)]
        );
        let all = vec![u64::MAX; 2];
        assert_eq!(dirty_runs(&all, 100), vec![(0, 100)]);
        assert_eq!(dirty_runs(&[0u64; 4], 200), vec![]);
    }

    #[test]
    fn parity_created_overwritten_and_boundary_needles() {
        let chunk_size = 256;
        let num_chunks = 16;
        let ram_size = chunk_size * num_chunks;

        // Build baseline image with sparse holes and data chunks.
        let mut base = vec![0u8; ram_size];
        // Chunk 1: interior needle + overlapping needle
        base[chunk_size + 10..chunk_size + 26].copy_from_slice(b"4242424242424242");
        base[chunk_size + 50..chunk_size + 56].copy_from_slice(b"aaaaaa");
        // Boundary chunk 1 -> chunk 2 (UTF-16LE ending in 0x00 into chunk 2, and Latin-1 crossing)
        base[2 * chunk_size - 4..2 * chunk_size + 12].copy_from_slice(b"4242424242424242");
        // Boundary chunk 2 -> chunk 3 (chunk 3 is a zero hole!): UTF-16LE of "ab" is [b'a', 0, b'b', 0]
        base[3 * chunk_size - 3..3 * chunk_size].copy_from_slice(&[b'a', 0, b'b']);
        // Chunk 5 (after hole 3..5): UTF-16LE "secret"
        let secret_u16: Vec<u8> = "secret"
            .encode_utf16()
            .flat_map(|u| u.to_le_bytes())
            .collect();
        base[5 * chunk_size + 20..5 * chunk_size + 20 + secret_u16.len()]
            .copy_from_slice(&secret_u16);
        // Chunk 7 -> chunk 8 boundary: "secret" crossing into chunk 8
        base[8 * chunk_size - 3..8 * chunk_size + 3].copy_from_slice(b"secret");

        let mut non_zero_chunks = Vec::new();
        for c in 0..num_chunks {
            let slice = &base[c * chunk_size..(c + 1) * chunk_size];
            if slice.iter().any(|&b| b != 0) {
                non_zero_chunks.push((c, slice));
            }
        }
        let (path, f) = temp_sparse_file("parity", ram_size, &non_zero_chunks, chunk_size);

        let needles: Vec<String> = vec![
            "".into(),
            "4242424242424242".into(),
            "aa".into(),
            "ab".into(),
            "secret".into(),
            "€42".into(),
            "\0".into(),
            "\0\0".into(),
        ];

        let idx = SnapshotIndex::build(&f, ram_size, chunk_size, &needles);

        // 1. No dirty chunks: must match baseline exactly.
        let empty_bm = make_dirty_bitmap(num_chunks, &[]);
        let got0 = unsafe { idx.count_branch(base.as_ptr(), &empty_bm, &needles) };
        for n in &needles {
            assert_eq!(
                got0[n],
                ref_combined(&base, n),
                "baseline mismatch for {n:?}"
            );
        }

        // 2. Branch mutates several chunks:
        //    - Overwrite needle in chunk 1
        //    - Create new needle in chunk 3 (previously a zero hole!) and crossing 3 -> 4 (4 is still a hole!)
        //    - Create clean-to-dirty boundary match from chunk 7 (clean) into chunk 8 (dirty)
        //    - Create Unicode needle in chunk 10 (previously a hole)
        let mut branch = base.clone();
        // Overwrite chunk 1 completely with 'X'
        branch[chunk_size..2 * chunk_size].fill(b'X');
        // Write "4242424242424242" in chunk 3 and "a\0b" at end of chunk 3 (into zero hole chunk 4!)
        branch[3 * chunk_size + 12..3 * chunk_size + 28].copy_from_slice(b"4242424242424242");
        branch[4 * chunk_size - 3..4 * chunk_size].copy_from_slice(&[b'a', 0, b'b']);
        // Break "secret" at boundary 7 -> 8 by overwriting chunk 8 start, and add new "secret" inside chunk 8
        branch[8 * chunk_size..8 * chunk_size + 3].copy_from_slice(b"ZZZ");
        branch[8 * chunk_size + 40..8 * chunk_size + 46].copy_from_slice(b"secret");
        // Write Unicode "€42" in chunk 10
        let euro = "€42".as_bytes();
        branch[10 * chunk_size + 100..10 * chunk_size + 100 + euro.len()].copy_from_slice(euro);

        let dirty_bm = make_dirty_bitmap(num_chunks, &[1, 3, 8, 10]);
        let got1 = unsafe { idx.count_branch(branch.as_ptr(), &dirty_bm, &needles) };
        for n in &needles {
            assert_eq!(
                got1[n],
                ref_combined(&branch, n),
                "delta mismatch for {n:?}"
            );
        }

        let _ = std::fs::remove_file(path);
    }

    #[test]
    fn parity_long_needle_spanning_multiple_chunks() {
        let chunk_size = 64;
        let num_chunks = 12;
        let ram_size = chunk_size * num_chunks;
        let long_needle = "A".repeat(150); // spans 3 chunks (> chunk_size + 1)
        let zero_long = "\0".repeat(150);

        let mut base = vec![0u8; ram_size];
        base[100..250].copy_from_slice(long_needle.as_bytes());
        let mut nz = Vec::new();
        for c in 0..num_chunks {
            let s = &base[c * chunk_size..(c + 1) * chunk_size];
            if s.iter().any(|&b| b != 0) {
                nz.push((c, s));
            }
        }
        let (path, f) = temp_sparse_file("long", ram_size, &nz, chunk_size);
        let needles = vec![long_needle.clone(), zero_long.clone()];
        let idx = SnapshotIndex::build(&f, ram_size, chunk_size, &needles);

        let bm0 = make_dirty_bitmap(num_chunks, &[]);
        let got0 = unsafe { idx.count_branch(base.as_ptr(), &bm0, &needles) };
        for n in &needles {
            assert_eq!(got0[n], ref_combined(&base, n), "long baseline mismatch");
        }

        // Dirty chunk 3 (part of the match at 100..250) and chunk 9 (inside a zero hole)
        let mut branch = base.clone();
        branch[3 * chunk_size + 5] = b'B';
        branch[9 * chunk_size + 10] = b'Z';
        let bm1 = make_dirty_bitmap(num_chunks, &[3, 9]);
        let got1 = unsafe { idx.count_branch(branch.as_ptr(), &bm1, &needles) };
        for n in &needles {
            assert_eq!(got1[n], ref_combined(&branch, n), "long delta mismatch");
        }

        let _ = std::fs::remove_file(path);
    }

    #[test]
    fn untouched_sparse_zero_pages_are_never_faulted() {
        unsafe extern "C" {
            fn mmap(
                addr: *mut std::ffi::c_void,
                len: usize,
                prot: i32,
                flags: i32,
                fd: i32,
                off: i64,
            ) -> *mut std::ffi::c_void;
            fn mprotect(addr: *mut std::ffi::c_void, len: usize, prot: i32) -> i32;
            fn munmap(addr: *mut std::ffi::c_void, len: usize) -> i32;
        }

        let chunk_size = 16384;
        let num_chunks = 64; // 1 MiB
        let ram_size = chunk_size * num_chunks;
        let data_chunk = vec![b'4'; chunk_size];
        // Put data only in chunk 2 and chunk 50; leave chunks 10..40 as a big sparse zero hole.
        let (path, f) = temp_sparse_file(
            "mprotect",
            ram_size,
            &[(2, &data_chunk), (50, &data_chunk)],
            chunk_size,
        );

        assert_eq!(
            find_data_extents(&f, ram_size, chunk_size),
            vec![(2, 3), (50, 51)]
        );

        let needles = vec![
            "4242424242424242".to_string(),
            "\0\0".to_string(),
            "ab".to_string(),
        ];
        let idx = SnapshotIndex::build(&f, ram_size, chunk_size, &needles);

        let ptr = unsafe {
            mmap(
                std::ptr::null_mut(),
                ram_size,
                0x1 | 0x2,
                0x02,
                f.as_raw_fd(),
                0,
            )
        };
        assert!(ptr as isize != -1);

        // Protect untouched zero-hole chunks 10..40 with PROT_NONE (0): any read/fault triggers SIGSEGV.
        let hole_start = 10 * chunk_size;
        let hole_len = 30 * chunk_size;
        let rc = unsafe { mprotect(ptr.cast::<u8>().add(hole_start).cast(), hole_len, 0) };
        assert_eq!(rc, 0);

        // Dirty chunk 9 (immediately before hole 10..40) and chunk 40 (immediately after hole 10..40),
        // including a UTF-16LE "ab" ([b'a', 0, b'b', 0]) crossing from chunk 9 into hole chunk 10!
        unsafe {
            let s9 =
                std::slice::from_raw_parts_mut(ptr.cast::<u8>().add(9 * chunk_size), chunk_size);
            s9[..16].copy_from_slice(b"4242424242424242");
            s9[chunk_size - 3..chunk_size].copy_from_slice(&[b'a', 0, b'b']);
            let s40 =
                std::slice::from_raw_parts_mut(ptr.cast::<u8>().add(40 * chunk_size), chunk_size);
            s40[..16].copy_from_slice(b"4242424242424242");
        }
        let dirty_bm = make_dirty_bitmap(num_chunks, &[9, 40]);
        let hits = unsafe { idx.count_branch(ptr.cast::<u8>(), &dirty_bm, &needles) };
        assert_eq!(hits["4242424242424242"], 2);
        assert_eq!(hits["ab"], 1);

        unsafe { munmap(ptr, ram_size) };
        let _ = std::fs::remove_file(path);
    }

    #[test]
    fn parity_all_dispatch_paths_and_edge_chunks() {
        let chunk_size = 128;
        let num_chunks = 20;
        let ram_size = chunk_size * num_chunks;

        // Deterministic PRNG (xorshift64)
        let mut rng: u64 = 0x1234_5678_9abc_def0;
        let mut next = || -> u64 {
            rng ^= rng << 13;
            rng ^= rng >> 7;
            rng ^= rng << 17;
            rng
        };

        let mut base = vec![0u8; ram_size];
        // Populate chunks 0, 1, 5, 6, 12, 19 (including first and last chunk)
        let alphabet = b"abcdefgh0123\0";
        for &c in &[0usize, 1, 5, 6, 12, 19] {
            for b in &mut base[c * chunk_size..(c + 1) * chunk_size] {
                *b = alphabet[(next() as usize) % alphabet.len()];
            }
        }
        let mut nz = Vec::new();
        for c in 0..num_chunks {
            let s = &base[c * chunk_size..(c + 1) * chunk_size];
            if s.iter().any(|&b| b != 0) {
                nz.push((c, s));
            }
        }
        let (path, f) = temp_sparse_file("dispatch", ram_size, &nz, chunk_size);

        // Test all 3 Dispatch modes: Single (1 first byte), Few (3 first bytes), Table (7 first bytes)
        let needle_sets: Vec<Vec<String>> = vec![
            vec!["ab".into()],
            vec!["ab".into(), "cd".into(), "ef".into()],
            vec![
                "ab".into(),
                "cd".into(),
                "ef".into(),
                "gh".into(),
                "01".into(),
                "23".into(),
                "\0\0".into(),
            ],
        ];

        for needles in &needle_sets {
            let idx = SnapshotIndex::build(&f, ram_size, chunk_size, needles);
            for round in 0..5 {
                let mut branch = base.clone();
                let mut dirty = Vec::new();
                for c in 0..num_chunks {
                    if (next() + round) % 3 == 0 {
                        dirty.push(c);
                        for b in &mut branch[c * chunk_size..(c + 1) * chunk_size] {
                            *b = alphabet[(next() as usize) % alphabet.len()];
                        }
                    }
                }
                let bm = make_dirty_bitmap(num_chunks, &dirty);
                let got = unsafe { idx.count_branch(branch.as_ptr(), &bm, needles) };
                for n in needles {
                    assert_eq!(
                        got[n],
                        ref_combined(&branch, n),
                        "mismatch for {n:?} in round {round}"
                    );
                }
            }
        }

        let _ = std::fs::remove_file(path);
    }

    #[test]
    #[ignore]
    fn bench_2gib_sparse() {
        unsafe extern "C" {
            fn mmap(
                addr: *mut std::ffi::c_void,
                len: usize,
                prot: i32,
                flags: i32,
                fd: i32,
                off: i64,
            ) -> *mut std::ffi::c_void;
            fn munmap(addr: *mut std::ffi::c_void, len: usize) -> i32;
        }
        let chunk_size = 16384;
        let ram_size = 2048 << 20; // 2 GiB
        let non_zero_chunks = 47_796usize;
        let path =
            std::env::temp_dir().join(format!("glimpse-bench-2gib-{}.raw", std::process::id()));
        let f = File::options()
            .read(true)
            .write(true)
            .create(true)
            .truncate(true)
            .open(&path)
            .unwrap();
        f.set_len(ram_size as u64).unwrap();

        // Populate 47,796 non-zero 16 KiB chunks (~747 MiB) with deterministic data.
        let mut block = vec![0u8; chunk_size];
        for (i, b) in block.iter_mut().enumerate() {
            *b = ((i.wrapping_mul(31) ^ 0x5a) & 0xff) as u8;
        }
        for k in 0..non_zero_chunks {
            // Spread across the 2 GiB address space in realistic contiguous runs + holes.
            let c = if k < 40_000 {
                k
            } else {
                80_000 + (k - 40_000) * 2
            };
            f.write_all_at(&block, (c * chunk_size) as u64).unwrap();
        }

        let needles = vec!["4242424242424242".to_string()];

        // After: one-time baseline scan via SEEK_DATA/SEEK_HOLE.
        let t_base = Instant::now();
        let idx = SnapshotIndex::build(&f, ram_size, chunk_size, &needles);
        let base_ms = t_base.elapsed().as_secs_f64() * 1e3;

        // Simulate 2 branches, each dirtying 1,024 chunks (16 MiB) of guest RAM.
        let dirty_chunks: Vec<usize> = (0..1024).map(|i| 1000 + i * 3).collect();
        let mut delta_times = Vec::new();
        let mut before_ms = 0.0;
        for b in 0..2 {
            let ptr = unsafe {
                mmap(
                    std::ptr::null_mut(),
                    ram_size,
                    0x1 | 0x2,
                    0x02,
                    f.as_raw_fd(),
                    0,
                )
            };
            assert!(ptr as isize != -1);
            unsafe {
                for &c in &dirty_chunks {
                    let s = std::slice::from_raw_parts_mut(
                        ptr.cast::<u8>().add(c * chunk_size),
                        chunk_size,
                    );
                    s[0] = b as u8 + 1;
                }
                // Plant one needle in branch 1.
                if b == 1 {
                    let s = std::slice::from_raw_parts_mut(
                        ptr.cast::<u8>().add(dirty_chunks[5] * chunk_size),
                        chunk_size,
                    );
                    s[100..116].copy_from_slice(b"4242424242424242");
                }
            }
            let bm = make_dirty_bitmap(ram_size / chunk_size, &dirty_chunks);
            let t_delta = Instant::now();
            let got = unsafe { idx.count_branch(ptr.cast::<u8>(), &bm, &needles) };
            let delta_ms = t_delta.elapsed().as_secs_f64() * 1e3;
            delta_times.push(delta_ms);
            assert_eq!(got["4242424242424242"], b);

            if b == 0 {
                let ram = unsafe { std::slice::from_raw_parts(ptr.cast::<u8>(), ram_size) };
                let t_old = Instant::now();
                let old_hits = ref_combined(ram, "4242424242424242");
                before_ms = t_old.elapsed().as_secs_f64() * 1e3;
                assert_eq!(old_hits, got["4242424242424242"]);
            }
            unsafe { munmap(ptr, ram_size) };
        }

        println!(
            "BENCH 2 GiB sparse ({non_zero_chunks} non-zero chunks): before={before_ms:.1} ms/branch | baseline={base_ms:.1} ms (once) | delta={:.2} ms, {:.2} ms (1024 dirty chunks/branch)",
            delta_times[0], delta_times[1]
        );
        let _ = std::fs::remove_file(path);
    }
}
