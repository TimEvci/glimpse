#![allow(dead_code)]
use std::collections::BTreeMap;
use std::io::{Read, Write};
use std::os::unix::fs::{MetadataExt, PermissionsExt};
use std::path::Path;

pub const END: u8 = 0;
pub const FILE: u8 = 1;
pub const LINK: u8 = 2;
pub const DIR: u8 = 3;
pub const DELETE: u8 = 4;

#[derive(Clone, Debug)]
pub struct Entry {
    pub kind: u8,
    pub mode: u32,
    pub hash: u64,
    pub size: u64,
    pub mtime: i64,
}

impl PartialEq for Entry {
    fn eq(&self, o: &Entry) -> bool {
        self.kind == o.kind && self.mode == o.mode && self.hash == o.hash
    }
}

fn fnv(h: u64, bytes: &[u8]) -> u64 {
    bytes
        .iter()
        .fold(h, |h, &b| (h ^ b as u64).wrapping_mul(0x100_0000_01b3))
}

fn content_hash(bytes: &[u8]) -> u64 {
    let mut h = 0xcbf2_9ce4_8422_2325u64 ^ bytes.len() as u64;
    let (words, rest) = bytes.as_chunks::<8>();
    for w in words {
        h = (h ^ u64::from_le_bytes(*w))
            .wrapping_mul(0x100_0000_01b3)
            .rotate_left(29);
    }
    fnv(h, rest)
}

fn walk(root: &Path, rel: &str, skip: &[&str], out: &mut Vec<String>) {
    let dir = if rel.is_empty() {
        root.to_path_buf()
    } else {
        root.join(rel)
    };
    let Ok(read) = std::fs::read_dir(&dir) else {
        return;
    };
    let mut names: Vec<String> = read
        .filter_map(|e| e.ok())
        .map(|e| e.file_name().to_string_lossy().into_owned())
        .collect();
    names.sort();
    for name in names {
        let r = if rel.is_empty() {
            name
        } else {
            format!("{rel}/{name}")
        };
        if skip.iter().any(|s| r.contains(s)) {
            continue;
        }
        let meta = std::fs::symlink_metadata(root.join(&r));
        out.push(r.clone());
        if meta.is_ok_and(|m| m.is_dir()) {
            walk(root, &r, skip, out);
        }
    }
}

pub fn entries(root: &Path) -> Vec<String> {
    let mut out = Vec::new();
    walk(root, "", &[], &mut out);
    out
}

fn link_target(p: &Path) -> Vec<u8> {
    std::fs::read_link(p)
        .map(|t| t.to_string_lossy().into_owned().into_bytes())
        .unwrap_or_default()
}

pub fn manifest(
    root: &Path,
    old: Option<&BTreeMap<String, Entry>>,
    skip: &[&str],
) -> BTreeMap<String, Entry> {
    let mut m = BTreeMap::new();
    let mut list = Vec::new();
    walk(root, "", skip, &mut list);
    for rel in list {
        let p = root.join(&rel);
        let Ok(meta) = std::fs::symlink_metadata(&p) else {
            continue;
        };
        let mode = meta.mode() & 0o7777;
        let (size, mtime) = (
            meta.size(),
            meta.mtime() * 1_000_000_000 + meta.mtime_nsec(),
        );
        let (kind, hash) = if meta.file_type().is_symlink() {
            (LINK, content_hash(&link_target(&p)))
        } else if meta.is_dir() {
            (DIR, 0)
        } else if let Some(e) = old
            .and_then(|o| o.get(&rel))
            .filter(|e| e.kind == FILE && e.size == size && e.mtime == mtime)
        {
            (FILE, e.hash)
        } else {
            (FILE, content_hash(&std::fs::read(&p).unwrap_or_default()))
        };
        m.insert(
            rel,
            Entry {
                kind,
                mode,
                hash,
                size,
                mtime,
            },
        );
    }
    m
}

pub fn tree_hash(root: &Path) -> u64 {
    let mut h = 0xcbf2_9ce4_8422_2325u64;
    for rel in entries(root) {
        let p = root.join(&rel);
        let Ok(meta) = std::fs::symlink_metadata(&p) else {
            continue;
        };
        h = fnv(h, rel.as_bytes());
        if meta.file_type().is_symlink() {
            h = fnv(h, b"\0l");
            h = fnv(h, &link_target(&p));
        } else if meta.is_dir() {
            h = fnv(h, b"\0d");
        } else {
            h = fnv(h, b"\0f");
            h = fnv(h, &(meta.mode() & 0o777).to_le_bytes());
            h = fnv(h, &std::fs::read(&p).unwrap_or_default());
        }
        h = fnv(h, b"\xff");
    }
    h
}

pub fn push_entry(out: &mut Vec<u8>, op: u8, mode: u32, path: &str, data: &[u8]) {
    out.push(op);
    out.extend_from_slice(&mode.to_le_bytes());
    out.extend_from_slice(&(path.len() as u32).to_le_bytes());
    out.extend_from_slice(&(data.len() as u64).to_le_bytes());
    out.extend_from_slice(path.as_bytes());
    out.extend_from_slice(data);
}

pub struct Delta {
    pub stream: Vec<u8>,
    pub sent: usize,
    pub deleted: usize,
    pub total: usize,
}

pub fn delta(
    host: &Path,
    guest: &str,
    old: Option<&BTreeMap<String, Entry>>,
    new: &BTreeMap<String, Entry>,
) -> Delta {
    let mut d = Delta {
        stream: Vec::new(),
        sent: 0,
        deleted: 0,
        total: new.len(),
    };
    match old {
        None => push_entry(&mut d.stream, DELETE, 0, guest, &[]),
        Some(old) => {
            for rel in old.keys().filter(|k| !new.contains_key(*k)) {
                push_entry(&mut d.stream, DELETE, 0, &format!("{guest}/{rel}"), &[]);
                d.deleted += 1;
            }
        }
    }
    for (rel, e) in new {
        if old.and_then(|o| o.get(rel)) == Some(e) {
            continue;
        }
        let p = host.join(rel);
        let target = format!("{guest}/{rel}");
        if let Some(prev) = old.and_then(|o| o.get(rel))
            && prev.kind != e.kind
        {
            push_entry(&mut d.stream, DELETE, 0, &target, &[]);
        }
        match e.kind {
            DIR => push_entry(&mut d.stream, DIR, e.mode, &target, &[]),
            LINK => push_entry(&mut d.stream, LINK, e.mode, &target, &link_target(&p)),
            _ => push_entry(
                &mut d.stream,
                FILE,
                e.mode,
                &target,
                &std::fs::read(&p).unwrap_or_default(),
            ),
        }
        d.sent += 1;
    }
    push_entry(&mut d.stream, END, 0, "", &[]);
    d
}

pub fn save_manifests(path: &Path, all: &BTreeMap<String, BTreeMap<String, Entry>>) {
    let mut text = String::new();
    for (guest, m) in all {
        for (rel, e) in m {
            text.push_str(&format!(
                "{guest}\t{rel}\t{}\t{:o}\t{:016x}\t{}\t{}\n",
                e.kind, e.mode, e.hash, e.size, e.mtime
            ));
        }
    }
    std::fs::write(path, text).expect("write files.tsv");
}

pub fn load_manifests(path: &Path) -> BTreeMap<String, BTreeMap<String, Entry>> {
    let mut all: BTreeMap<String, BTreeMap<String, Entry>> = BTreeMap::new();
    let Ok(text) = std::fs::read_to_string(path) else {
        return all;
    };
    for line in text.lines() {
        let f: Vec<&str> = line.split('\t').collect();
        if f.len() != 7 {
            continue;
        }
        let e = Entry {
            kind: f[2].parse().unwrap_or(FILE),
            mode: u32::from_str_radix(f[3], 8).unwrap_or(0o644),
            hash: u64::from_str_radix(f[4], 16).unwrap_or(0),
            size: f[5].parse().unwrap_or(u64::MAX),
            mtime: f[6].parse().unwrap_or(0),
        };
        all.entry(f[0].to_string())
            .or_default()
            .insert(f[1].to_string(), e);
    }
    all
}

pub struct Applied {
    pub files: usize,
    pub links: usize,
    pub dirs: usize,
    pub deleted: usize,
    pub bytes: u64,
}

fn remove(p: &Path) {
    match std::fs::symlink_metadata(p) {
        Ok(m) if m.is_dir() => {
            let _ = std::fs::remove_dir_all(p);
        }
        Ok(_) => {
            let _ = std::fs::remove_file(p);
        }
        Err(_) => {}
    }
}

pub fn apply(r: &mut impl Read) -> std::io::Result<Applied> {
    let mut a = Applied {
        files: 0,
        links: 0,
        dirs: 0,
        deleted: 0,
        bytes: 0,
    };
    loop {
        let mut h = [0u8; 17];
        r.read_exact(&mut h)?;
        let op = h[0];
        let mode = u32::from_le_bytes(h[1..5].try_into().unwrap());
        let plen = u32::from_le_bytes(h[5..9].try_into().unwrap()) as usize;
        let dlen = u64::from_le_bytes(h[9..17].try_into().unwrap());
        let mut path = vec![0u8; plen];
        r.read_exact(&mut path)?;
        let path = String::from_utf8_lossy(&path).into_owned();
        let p = Path::new(&path);
        match op {
            END => return Ok(a),
            DELETE => {
                remove(p);
                a.deleted += 1;
            }
            DIR => {
                std::fs::create_dir_all(p)?;
                std::fs::set_permissions(p, std::fs::Permissions::from_mode(mode))?;
                a.dirs += 1;
            }
            LINK => {
                let mut target = vec![0u8; dlen as usize];
                r.read_exact(&mut target)?;
                if let Some(parent) = p.parent() {
                    std::fs::create_dir_all(parent)?;
                }
                remove(p);
                std::os::unix::fs::symlink(String::from_utf8_lossy(&target).as_ref(), p)?;
                a.links += 1;
            }
            _ => {
                if let Some(parent) = p.parent() {
                    std::fs::create_dir_all(parent)?;
                }
                if std::fs::symlink_metadata(p).is_ok_and(|m| !m.is_file()) {
                    remove(p);
                }
                let mut f = std::fs::File::create(p)?;
                let n = std::io::copy(&mut (&mut *r).take(dlen), &mut f)?;
                f.flush()?;
                if n != dlen {
                    return Err(std::io::Error::new(
                        std::io::ErrorKind::UnexpectedEof,
                        "short file",
                    ));
                }
                f.set_permissions(std::fs::Permissions::from_mode(mode))?;
                a.files += 1;
                a.bytes += n;
            }
        }
    }
}
