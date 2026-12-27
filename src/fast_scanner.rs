// Fast native multi-threaded filesystem scanner & SWR disk cache for COSMIC Files
// Replaces single-threaded GNU `du` and slow Python `os.walk` with parallel Rust lstat traversal.

use std::collections::{HashMap, HashSet};
use std::fs;
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Mutex;
use std::time::{SystemTime, UNIX_EPOCH};

#[derive(Debug, Clone)]
pub struct FastDirEntry {
    pub name: String,
    pub path: PathBuf,
    pub bytes: u64,
    pub is_dir: bool,
}

#[derive(Debug, Clone)]
pub struct FastLargeFile {
    pub name: String,
    pub path: PathBuf,
    pub parent: PathBuf,
    pub bytes: u64,
    pub mtime_secs: u64,
}

#[derive(Debug, Clone)]
pub struct FastProjectBuild {
    pub path: PathBuf,
    pub parent: PathBuf,
    pub bytes: u64,
    pub age_days: u64,
}

fn worker_count(task_len: usize) -> usize {
    let cpus = std::thread::available_parallelism()
        .map(|n| n.get())
        .unwrap_or(4);
    task_len.min(cpus.clamp(2, 12)).max(1)
}

#[inline]
fn real_on_disk_bytes(meta: &fs::Metadata) -> u64 {
    let blocks_bytes = meta.blocks().saturating_mul(512);
    if blocks_bytes > 0 {
        blocks_bytes.min(meta.len().max(blocks_bytes))
    } else {
        0
    }
}

/// Measure total allocated on-disk bytes of a single file or directory subtree (same filesystem).
pub fn subtree_allocated_bytes(root: &Path, stay_dev: Option<u64>) -> u64 {
    let Ok(root_meta) = fs::symlink_metadata(root) else {
        return 0;
    };
    let dev = stay_dev.unwrap_or_else(|| root_meta.dev());
    if root_meta.dev() != dev {
        return 0;
    }
    if !root_meta.is_dir() {
        return root_meta.blocks().saturating_mul(512);
    }

    let mut total: u64 = root_meta.blocks().saturating_mul(512);
    let mut seen_hardlinks: HashSet<(u64, u64)> = HashSet::new();
    let mut stack: Vec<PathBuf> = vec![root.to_path_buf()];

    while let Some(dir) = stack.pop() {
        let Ok(rd) = fs::read_dir(&dir) else {
            continue;
        };
        for entry in rd.flatten() {
            let p = entry.path();
            let Ok(meta) = fs::symlink_metadata(&p) else {
                continue;
            };
            if meta.dev() != dev {
                continue;
            }
            if meta.is_dir() {
                total = total.saturating_add(meta.blocks().saturating_mul(512));
                stack.push(p);
            } else {
                if meta.nlink() > 1 && !seen_hardlinks.insert((meta.dev(), meta.ino())) {
                    continue;
                }
                total = total.saturating_add(meta.blocks().saturating_mul(512));
            }
        }
    }
    total
}

/// Parallel top-N immediate children size scanner (replaces `du -B1 -d 1 -x -a`).
pub fn fast_dir_children(scan_path: &Path, top_n: usize) -> Vec<FastDirEntry> {
    let Ok(root_meta) = fs::symlink_metadata(scan_path) else {
        return Vec::new();
    };
    let root_dev = root_meta.dev();
    let Ok(rd) = fs::read_dir(scan_path) else {
        return Vec::new();
    };

    let entries: Vec<PathBuf> = rd.flatten().map(|e| e.path()).collect();
    if entries.is_empty() {
        return Vec::new();
    }

    let next_idx = AtomicUsize::new(0);
    let results: Mutex<Vec<FastDirEntry>> = Mutex::new(Vec::with_capacity(entries.len()));
    let n_threads = worker_count(entries.len());

    std::thread::scope(|s| {
        for _ in 0..n_threads {
            s.spawn(|| {
                let mut local = Vec::new();
                loop {
                    let i = next_idx.fetch_add(1, Ordering::Relaxed);
                    if i >= entries.len() {
                        break;
                    }
                    let p = &entries[i];
                    let Ok(meta) = fs::symlink_metadata(p) else {
                        continue;
                    };
                    if meta.dev() != root_dev {
                        continue;
                    }
                    let is_dir = meta.is_dir();
                    let bytes = if is_dir {
                        subtree_allocated_bytes(p, Some(root_dev))
                    } else {
                        meta.blocks().saturating_mul(512)
                    };
                    if bytes > 0 {
                        let name = p
                            .file_name()
                            .map(|n| n.to_string_lossy().to_string())
                            .unwrap_or_else(|| p.to_string_lossy().to_string());
                        local.push(FastDirEntry {
                            name,
                            path: p.clone(),
                            bytes,
                            is_dir,
                        });
                    }
                }
                if !local.is_empty() {
                    if let Ok(mut guard) = results.lock() {
                        guard.extend(local);
                    }
                }
            });
        }
    });

    let mut out = results.into_inner().unwrap_or_default();
    out.sort_by(|a, b| b.bytes.cmp(&a.bytes));
    out.truncate(top_n);
    out
}

/// Fast parallel directory size map for immediate children (used by App Manager).
pub fn fast_dir_size_map(base: &Path) -> HashMap<PathBuf, u64> {
    let mut map = HashMap::new();
    for item in fast_dir_children(base, 512) {
        map.insert(item.path, item.bytes);
    }
    map
}

fn should_skip_large_dir(name: &str) -> bool {
    matches!(
        name,
        ".git"
            | ".cache"
            | ".local"
            | ".cargo"
            | ".rustup"
            | ".npm"
            | "node_modules"
            | ".venv"
            | "$RECYCLE.BIN"
            | "System Volume Information"
            | "lost+found"
    ) || name.starts_with(".Trash")
}

/// Fast parallel Large File Radar (replaces single-threaded Python `os.walk`).
pub fn fast_scan_large_files(
    root: &Path,
    min_bytes: u64,
    top_n: usize,
) -> Vec<FastLargeFile> {
    let Ok(root_meta) = fs::symlink_metadata(root) else {
        return Vec::new();
    };
    let root_dev = root_meta.dev();
    let Ok(rd) = fs::read_dir(root) else {
        return Vec::new();
    };

    let mut top_dirs: Vec<PathBuf> = Vec::new();
    let mut direct_hits: Vec<FastLargeFile> = Vec::new();

    for entry in rd.flatten() {
        let p = entry.path();
        let Ok(meta) = fs::symlink_metadata(&p) else {
            continue;
        };
        if meta.dev() != root_dev || meta.file_type().is_symlink() {
            continue;
        }
        if meta.is_dir() {
            let name = p.file_name().and_then(|n| n.to_str()).unwrap_or("");
            if !should_skip_large_dir(name) {
                top_dirs.push(p);
            }
        } else {
            let real_b = meta.len().min(real_on_disk_bytes(&meta));
            if real_b >= min_bytes {
                let name = p
                    .file_name()
                    .map(|n| n.to_string_lossy().to_string())
                    .unwrap_or_default();
                direct_hits.push(FastLargeFile {
                    name,
                    parent: root.to_path_buf(),
                    path: p,
                    bytes: real_b,
                    mtime_secs: meta.mtime().max(0) as u64,
                });
            }
        }
    }

    let next_idx = AtomicUsize::new(0);
    let hits: Mutex<Vec<FastLargeFile>> = Mutex::new(direct_hits);
    let n_threads = worker_count(top_dirs.len());

    std::thread::scope(|s| {
        for _ in 0..n_threads {
            s.spawn(|| {
                let mut local_hits = Vec::new();
                loop {
                    let i = next_idx.fetch_add(1, Ordering::Relaxed);
                    if i >= top_dirs.len() {
                        break;
                    }
                    let mut stack = vec![top_dirs[i].clone()];
                    while let Some(dir) = stack.pop() {
                        let Ok(rd) = fs::read_dir(&dir) else {
                            continue;
                        };
                        for entry in rd.flatten() {
                            let p = entry.path();
                            let Ok(meta) = fs::symlink_metadata(&p) else {
                                continue;
                            };
                            if meta.dev() != root_dev || meta.file_type().is_symlink() {
                                continue;
                            }
                            if meta.is_dir() {
                                let name = p.file_name().and_then(|n| n.to_str()).unwrap_or("");
                                if !should_skip_large_dir(name) {
                                    stack.push(p);
                                }
                            } else {
                                let real_b = meta.len().min(real_on_disk_bytes(&meta));
                                if real_b >= min_bytes {
                                    let name = p
                                        .file_name()
                                        .map(|n| n.to_string_lossy().to_string())
                                        .unwrap_or_default();
                                    local_hits.push(FastLargeFile {
                                        name,
                                        parent: dir.clone(),
                                        path: p,
                                        bytes: real_b,
                                        mtime_secs: meta.mtime().max(0) as u64,
                                    });
                                }
                            }
                        }
                    }
                }
                if !local_hits.is_empty() {
                    if let Ok(mut guard) = hits.lock() {
                        guard.extend(local_hits);
                    }
                }
            });
        }
    });

    let mut out = hits.into_inner().unwrap_or_default();
    out.sort_by(|a, b| b.bytes.cmp(&a.bytes));
    out.truncate(top_n);
    out
}

/// Fast parallel scanner for dormant project build directories under ~/projects.
pub fn fast_scan_project_builds(projects_dir: &Path, min_bytes: u64) -> Vec<FastProjectBuild> {
    if !projects_dir.is_dir() {
        return Vec::new();
    }
    const BUILD_NAMES: &[&str] = &["target", "node_modules", ".venv", "dist", "build", "__pycache__"];
    let mut candidates: Vec<PathBuf> = Vec::new();
    let mut stack: Vec<(PathBuf, usize)> = vec![(projects_dir.to_path_buf(), 0)];

    while let Some((dir, depth)) = stack.pop() {
        if depth >= 4 {
            continue;
        }
        let Ok(rd) = fs::read_dir(&dir) else {
            continue;
        };
        for entry in rd.flatten() {
            let p = entry.path();
            let Ok(meta) = fs::symlink_metadata(&p) else {
                continue;
            };
            if !meta.is_dir() || meta.file_type().is_symlink() {
                continue;
            }
            let name = p.file_name().and_then(|n| n.to_str()).unwrap_or("");
            if BUILD_NAMES.contains(&name) {
                candidates.push(p);
            } else if !name.starts_with('.') {
                stack.push((p, depth + 1));
            }
        }
    }

    if candidates.is_empty() {
        return Vec::new();
    }

    let now_secs = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    let next_idx = AtomicUsize::new(0);
    let results: Mutex<Vec<FastProjectBuild>> = Mutex::new(Vec::new());
    let n_threads = worker_count(candidates.len());

    std::thread::scope(|s| {
        for _ in 0..n_threads {
            s.spawn(|| {
                let mut local = Vec::new();
                loop {
                    let i = next_idx.fetch_add(1, Ordering::Relaxed);
                    if i >= candidates.len() {
                        break;
                    }
                    let p = &candidates[i];
                    let bytes = subtree_allocated_bytes(p, None);
                    if bytes >= min_bytes {
                        let mtime = fs::metadata(p)
                            .map(|m| m.mtime().max(0) as u64)
                            .unwrap_or(now_secs);
                        let age_days = now_secs.saturating_sub(mtime) / 86400;
                        let parent = p.parent().unwrap_or(projects_dir).to_path_buf();
                        local.push(FastProjectBuild {
                            path: p.clone(),
                            parent,
                            bytes,
                            age_days,
                        });
                    }
                }
                if !local.is_empty() {
                    if let Ok(mut guard) = results.lock() {
                        guard.extend(local);
                    }
                }
            });
        }
    });

    let mut out = results.into_inner().unwrap_or_default();
    out.sort_by(|a, b| b.bytes.cmp(&a.bytes));
    out
}

// =========================================================================
// SWR (Stale-While-Revalidate) Disk Cache under ~/.cache/cosmic-files-dashboard
// =========================================================================

fn cache_dir() -> PathBuf {
    let dir = crate::home_dir().join(".cache/cosmic-files-dashboard");
    let _ = fs::create_dir_all(&dir);
    dir
}

pub fn now_unix_secs() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

fn dir_cache_filename(dir: &Path) -> PathBuf {
    // Simple deterministic hex hash of path bytes (FNV-1a 64-bit)
    let mut h: u64 = 0xcbf29ce484222325;
    for b in dir.to_string_lossy().as_bytes() {
        h ^= *b as u64;
        h = h.wrapping_mul(0x100000001b3);
    }
    cache_dir().join(format!("dir_{:016x}.tsv", h))
}

pub fn save_dir_cache(dir: &Path, items: &[FastDirEntry]) {
    let mut buf = format!("TS\t{}\n", now_unix_secs());
    for it in items {
        let is_d = if it.is_dir { "1" } else { "0" };
        let clean_name = it.name.replace(['\t', '\n'], " ");
        let clean_path = it.path.to_string_lossy().replace(['\t', '\n'], " ");
        buf.push_str(&format!("{}\t{}\t{}\t{}\n", it.bytes, is_d, clean_name, clean_path));
    }
    let _ = fs::write(dir_cache_filename(dir), buf);
}

pub fn load_dir_cache(dir: &Path) -> Option<(u64, Vec<FastDirEntry>)> {
    let content = fs::read_to_string(dir_cache_filename(dir)).ok()?;
    let mut lines = content.lines();
    let header = lines.next()?;
    let ts: u64 = header.strip_prefix("TS\t")?.parse().ok()?;
    let mut items = Vec::new();
    for line in lines {
        let parts: Vec<&str> = line.splitn(4, '\t').collect();
        if parts.len() < 4 {
            continue;
        }
        let Ok(bytes) = parts[0].parse::<u64>() else {
            continue;
        };
        items.push(FastDirEntry {
            bytes,
            is_dir: parts[1] == "1",
            name: parts[2].to_string(),
            path: PathBuf::from(parts[3]),
        });
    }
    Some((ts, items))
}

pub fn save_updater_cache(updates: &HashMap<String, String>, health_summary: &str) {
    let mut buf = format!("TS\t{}\t{}\n", now_unix_secs(), health_summary.replace(['\t', '\n'], " "));
    for (id, hint) in updates {
        let clean_id = id.replace(['\t', '\n'], " ");
        let clean_hint = hint.replace(['\t', '\n'], " ");
        buf.push_str(&format!("{}\t{}\n", clean_id, clean_hint));
    }
    let _ = fs::write(cache_dir().join("updater_cache.tsv"), buf);
}

pub fn load_updater_cache() -> Option<(u64, String, HashMap<String, String>)> {
    let content = fs::read_to_string(cache_dir().join("updater_cache.tsv")).ok()?;
    let mut lines = content.lines();
    let header = lines.next()?;
    let hparts: Vec<&str> = header.splitn(3, '\t').collect();
    if hparts.len() < 2 || hparts[0] != "TS" {
        return None;
    }
    let ts: u64 = hparts[1].parse().ok()?;
    let health = hparts.get(2).copied().unwrap_or("").to_string();
    let mut map = HashMap::new();
    for line in lines {
        if let Some((id, hint)) = line.split_once('\t') {
            map.insert(id.to_string(), hint.to_string());
        }
    }
    Some((ts, health, map))
}
