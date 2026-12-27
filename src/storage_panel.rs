// Storage & System Overview Dashboard (Ring Pie Chart + Color-Coded Directory Ranking)

use cosmic::iced::mouse;
use cosmic::iced::widget::canvas::{self, Canvas, Frame, Geometry, Path, Stroke, Text};
use cosmic::iced::{Alignment, Border, Color, Length, Point, Rectangle, Renderer, Size, Task};
use cosmic::widget::{button, checkbox, container, divider, icon, scrollable, text, Column, Row};
use cosmic::Element;
use std::collections::{HashMap, HashSet};
use std::f32::consts::{FRAC_PI_2, TAU};
use std::fs;
use std::path::{Path as StdPath, PathBuf};
use std::process::Command;

#[derive(Debug, Clone)]
pub struct DiskInfo {
    pub label: String,
    pub device: String,
    pub fs_type: String,
    pub total: u64,
    pub used: u64,
    pub avail: u64,
    pub mount_point: PathBuf,
}

impl DiskInfo {
    pub fn used_ratio(&self) -> f32 {
        if self.total == 0 {
            0.0
        } else {
            (self.used as f64 / self.total as f64).clamp(0.0, 1.0) as f32
        }
    }
}

#[derive(Debug, Clone)]
pub struct DirUsage {
    pub name: String,
    pub path: PathBuf,
    pub bytes: u64,
    pub color_idx: usize,
    pub is_dir: bool,
}

#[derive(Debug, Clone, Default)]
pub struct SystemOverview {
    pub os_name: String,
    pub hostname: String,
    pub cpu_model: String,
    pub cpu_cores: usize,
    pub mem_used: u64,
    pub mem_total: u64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StorageTab {
    Overview,
    SmartClean,
    LargeFiles,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CleanTier {
    Green,
    Yellow,
    Red,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LargeFileFilter {
    All,
    Video,
    Archive,
    DiskImage,
    Model,
    Other,
}

impl LargeFileFilter {
    fn classify(name: &str) -> Self {
        let lower = name.to_lowercase();
        if lower.ends_with(".mp4")
            || lower.ends_with(".mkv")
            || lower.ends_with(".mov")
            || lower.ends_with(".avi")
            || lower.ends_with(".webm")
        {
            Self::Video
        } else if lower.ends_with(".zip")
            || lower.ends_with(".tar")
            || lower.ends_with(".gz")
            || lower.ends_with(".zst")
            || lower.ends_with(".7z")
            || lower.ends_with(".rar")
            || lower.ends_with(".xz")
        {
            Self::Archive
        } else if lower.ends_with(".iso")
            || lower.ends_with(".img")
            || lower.ends_with(".qcow2")
            || lower.ends_with(".vdi")
            || lower.ends_with(".vmdk")
        {
            Self::DiskImage
        } else if lower.ends_with(".gguf")
            || lower.ends_with(".safetensors")
            || lower.ends_with(".pt")
            || lower.ends_with(".bin")
            || lower.ends_with(".onnx")
        {
            Self::Model
        } else {
            Self::Other
        }
    }

    fn matches(self, name: &str) -> bool {
        self == Self::All || Self::classify(name) == self
    }
}

#[derive(Debug, Clone)]
pub struct CleanItem {
    pub tier: CleanTier,
    pub id: String,
    pub name: String,
    pub desc: String,
    pub bytes: u64,
    pub path: PathBuf,
    pub needs_sudo: bool,
}

#[derive(Debug, Clone)]
pub enum StorageMsg {
    SwitchTab(StorageTab),
    SelectDisk(PathBuf),
    DrillIntoDir(PathBuf),
    DrillUp,
    Refresh,
    DirsLoaded(PathBuf, Vec<DirUsage>),
    ScanClean,
    CleanLoaded(Vec<CleanItem>),
    ToggleCleanItem(String, bool),
    SelectAllGreen,
    ClearCleanSelection,
    RunCleanSelected,
    TrashLargeFile(String),
    SetLargeFilter(LargeFileFilter),
    SetLargeRoot(PathBuf),
    CleanFinished(Result<String, String>),
    DismissBanner,
    OpenPath(PathBuf),
    BackToFiles,
}

pub struct StoragePanelState {
    pub tab: StorageTab,
    pub disks: Vec<DiskInfo>,
    pub selected_disk: PathBuf,
    pub browse_dir: PathBuf,
    pub disk_dirs: Vec<DirUsage>,
    pub cache: HashMap<PathBuf, Vec<DirUsage>>,
    pub scanning: bool,
    pub sys: SystemOverview,
    pub initialized: bool,
    pub clean_items: Vec<CleanItem>,
    pub clean_loaded: bool,
    pub clean_scanning: bool,
    pub clean_busy: bool,
    pub clean_selected: HashSet<String>,
    pub clean_banner: Option<String>,
    pub large_filter: LargeFileFilter,
    pub large_scan_root: PathBuf,
}

impl Default for StoragePanelState {
    fn default() -> Self {
        Self {
            tab: StorageTab::Overview,
            disks: Vec::new(),
            selected_disk: PathBuf::from("/"),
            browse_dir: PathBuf::from("/"),
            disk_dirs: Vec::new(),
            cache: HashMap::new(),
            scanning: false,
            sys: SystemOverview::default(),
            initialized: false,
            clean_items: Vec::new(),
            clean_loaded: false,
            clean_scanning: false,
            clean_busy: false,
            clean_selected: HashSet::new(),
            clean_banner: None,
            large_filter: LargeFileFilter::All,
            large_scan_root: crate::home_dir(),
        }
    }
}

pub fn format_bytes_binary(bytes: u64) -> String {
    const UNITS: &[&str] = &["B", "KB", "MB", "GB", "TB"];
    let mut val = bytes as f64;
    let mut unit = 0;
    while val >= 1024.0 && unit + 1 < UNITS.len() {
        val /= 1024.0;
        unit += 1;
    }
    if unit == 0 {
        format!("{} B", bytes)
    } else {
        format!("{:.1} {}", val, UNITS[unit])
    }
}

pub fn load_system_overview() -> SystemOverview {
    let mut info = SystemOverview::default();
    if let Ok(os) = fs::read_to_string("/etc/os-release") {
        for line in os.lines() {
            if let Some(v) = line.strip_prefix("PRETTY_NAME=") {
                info.os_name = v.trim_matches('"').to_string();
                break;
            }
        }
    }
    if let Ok(h) = fs::read_to_string("/etc/hostname") {
        info.hostname = h.trim().to_string();
    }
    if let Ok(cpu) = fs::read_to_string("/proc/cpuinfo") {
        let mut cores = 0usize;
        for line in cpu.lines() {
            if line.starts_with("processor") {
                cores += 1;
            } else if info.cpu_model.is_empty() && line.starts_with("model name") {
                if let Some((_, v)) = line.split_once(':') {
                    info.cpu_model = v.trim().to_string();
                }
            }
        }
        info.cpu_cores = cores;
    }
    if let Ok(mem) = fs::read_to_string("/proc/meminfo") {
        let mut total_kb = 0u64;
        let mut avail_kb = 0u64;
        for line in mem.lines() {
            if let Some(rest) = line.strip_prefix("MemTotal:") {
                total_kb = rest
                    .split_whitespace()
                    .next()
                    .and_then(|s| s.parse().ok())
                    .unwrap_or(0);
            } else if let Some(rest) = line.strip_prefix("MemAvailable:") {
                avail_kb = rest
                    .split_whitespace()
                    .next()
                    .and_then(|s| s.parse().ok())
                    .unwrap_or(0);
            }
        }
        info.mem_total = total_kb * 1024;
        info.mem_used = total_kb.saturating_sub(avail_kb) * 1024;
    }
    info
}

pub fn list_disks() -> Vec<DiskInfo> {
    let mut mount_points: Vec<(String, PathBuf)> =
        vec![("系统根目录 (/)".to_string(), PathBuf::from("/"))];
    if let Ok(content) = fs::read_to_string("/proc/mounts") {
        for line in content.lines() {
            let parts: Vec<&str> = line.split_whitespace().collect();
            if parts.len() < 3 {
                continue;
            }
            let mp = parts[1].replace("\\040", " ");
            if mp.starts_with("/mnt/") || mp.starts_with("/run/media/") {
                let path = PathBuf::from(&mp);
                let label = path
                    .file_name()
                    .map(|n| n.to_string_lossy().to_string())
                    .unwrap_or_else(|| mp.clone());
                if !mount_points.iter().any(|(_, p)| p == &path) {
                    mount_points.push((label, path));
                }
            }
        }
    }

    let mut out = Vec::new();
    for (label, path) in mount_points {
        let Ok(res) = Command::new("df")
            .env("LC_ALL", "C")
            .args(["-B1", "--output=source,fstype,size,used,avail"])
            .arg(&path)
            .output()
        else {
            continue;
        };
        if !res.status.success() {
            continue;
        }
        let stdout = String::from_utf8_lossy(&res.stdout);
        let Some(line) = stdout.lines().nth(1) else {
            continue;
        };
        let parts: Vec<&str> = line.split_whitespace().collect();
        if parts.len() < 5 {
            continue;
        }
        let n = parts.len();
        let avail = parts[n - 1].parse::<u64>().unwrap_or(0);
        let used = parts[n - 2].parse::<u64>().unwrap_or(0);
        let total = parts[n - 3].parse::<u64>().unwrap_or(0);
        let fs_type = parts[n - 4].to_string();
        let device = parts[..n - 4].join(" ");
        out.push(DiskInfo {
            label,
            device,
            fs_type,
            total,
            used,
            avail,
            mount_point: path,
        });
    }
    out
}

pub fn analyze_dir_children(scan_path: &StdPath) -> Vec<DirUsage> {
    let raw = crate::fast_scanner::fast_dir_children(scan_path, 14);
    crate::fast_scanner::save_dir_cache(scan_path, &raw);
    raw.into_iter()
        .enumerate()
        .map(|(idx, e)| DirUsage {
            name: e.name,
            path: e.path,
            bytes: e.bytes,
            color_idx: idx,
            is_dir: e.is_dir,
        })
        .collect()
}

/// Resolve an arbitrary path inside a disk to its owning mount_point in `disks`.
pub fn resolve_mount_point(disks: &[DiskInfo], target: &StdPath) -> PathBuf {
    let mut best: Option<&PathBuf> = None;
    for d in disks {
        if target.starts_with(&d.mount_point) {
            match best {
                None => best = Some(&d.mount_point),
                Some(prev) if d.mount_point.as_os_str().len() > prev.as_os_str().len() => {
                    best = Some(&d.mount_point);
                }
                _ => {}
            }
        }
    }
    best.cloned().unwrap_or_else(|| PathBuf::from("/"))
}

fn parse_size_unit_token(num: &str, unit: &str) -> u64 {
    let val: f64 = num.parse().unwrap_or(0.0);
    let mult: f64 = match unit.to_ascii_uppercase().as_str() {
        "B" => 1.0,
        "K" | "KB" | "KIB" => 1024.0,
        "M" | "MB" | "MIB" => 1024.0 * 1024.0,
        "G" | "GB" | "GIB" => 1024.0 * 1024.0 * 1024.0,
        "T" | "TB" | "TIB" => 1024.0 * 1024.0 * 1024.0 * 1024.0,
        _ => 1.0,
    };
    (val * mult) as u64
}

fn probe_paccache_reclaimable() -> u64 {
    let Ok(out) = Command::new("timeout")
        .env("LC_ALL", "C")
        .args(["4", "paccache", "-dk2"])
        .output()
    else {
        return 0;
    };
    let txt = String::from_utf8_lossy(&out.stdout);
    // e.g. "finished dry run: 214 candidates (disk space saved: 1.84 GiB)"
    if let Some(pos) = txt.find("disk space saved:") {
        let rest = txt[pos + "disk space saved:".len()..].trim();
        let trimmed = rest.trim_end_matches(')').trim();
        let mut parts = trimmed.split_whitespace();
        if let (Some(n), Some(u)) = (parts.next(), parts.next()) {
            return parse_size_unit_token(n, u);
        }
    }
    0
}

fn probe_journal_bytes() -> u64 {
    let Ok(out) = Command::new("timeout")
        .env("LC_ALL", "C")
        .args(["3", "journalctl", "--disk-usage"])
        .output()
    else {
        return 0;
    };
    let txt = String::from_utf8_lossy(&out.stdout);
    // e.g. "Archived and active journals take up 412.0M in the file system."
    for tok in txt.split_whitespace() {
        let clean = tok.trim_end_matches('.');
        if clean.len() >= 2 {
            let split_at = clean
                .find(|c: char| !c.is_ascii_digit() && c != '.')
                .unwrap_or(0);
            if split_at > 0 {
                let (num, unit) = clean.split_at(split_at);
                if matches!(unit, "B" | "K" | "M" | "G" | "T") {
                    return parse_size_unit_token(num, unit);
                }
            }
        }
    }
    0
}

fn run_cleaner_scan(large_root: PathBuf) -> Vec<CleanItem> {
    let home = crate::home_dir();
    let home_str = home.to_string_lossy().to_string();

    let mut green = Vec::new();
    let mut yellow = Vec::new();
    let mut red = Vec::new();

    std::thread::scope(|s| {
        let h_green = s.spawn(|| {
            let mut g = Vec::new();
            let pac_b = probe_paccache_reclaimable();
            if pac_b >= 20 * 1024 * 1024 {
                g.push(CleanItem {
                    tier: CleanTier::Green,
                    id: "pacman_cache".to_string(),
                    name: "pacman 旧版本安装包缓存".to_string(),
                    desc: "执行 paccache -rk2，安全保留最近 2 个版本以便回滚".to_string(),
                    bytes: pac_b,
                    path: PathBuf::from("/var/cache/pacman/pkg"),
                    needs_sudo: true,
                });
            }
            let j_b = probe_journal_bytes();
            if j_b >= 150 * 1024 * 1024 {
                g.push(CleanItem {
                    tier: CleanTier::Green,
                    id: "journal_logs".to_string(),
                    name: "systemd 旧系统日志".to_string(),
                    desc: "仅保留最近 14 天日志（journalctl --vacuum-time=14d）".to_string(),
                    bytes: j_b.saturating_mul(65) / 100,
                    path: PathBuf::from("/var/log/journal"),
                    needs_sudo: true,
                });
            }
            let trash_dir = home.join(".local/share/Trash/files");
            let trash_b = crate::fast_scanner::subtree_allocated_bytes(&trash_dir, None);
            if trash_b >= 5 * 1024 * 1024 {
                g.push(CleanItem {
                    tier: CleanTier::Green,
                    id: "trash".to_string(),
                    name: "系统回收站".to_string(),
                    desc: "清空 ~/.local/share/Trash 中已删除的文件".to_string(),
                    bytes: trash_b,
                    path: trash_dir,
                    needs_sudo: false,
                });
            }
            let thumb_dir = home.join(".cache/thumbnails");
            let thumb_b = crate::fast_scanner::subtree_allocated_bytes(&thumb_dir, None);
            if thumb_b >= 10 * 1024 * 1024 {
                g.push(CleanItem {
                    tier: CleanTier::Green,
                    id: "thumbnails".to_string(),
                    name: "图片与视频缩略图缓存".to_string(),
                    desc: "清理 ~/.cache/thumbnails，浏览时自动按需重建".to_string(),
                    bytes: thumb_b,
                    path: thumb_dir,
                    needs_sudo: false,
                });
            }
            let mut browser_b = 0u64;
            for sub in ["mozilla", "microsoft-edge", "google-chrome", "chromium"] {
                browser_b = browser_b.saturating_add(
                    crate::fast_scanner::subtree_allocated_bytes(&home.join(".cache").join(sub), None),
                );
            }
            if browser_b >= 30 * 1024 * 1024 {
                g.push(CleanItem {
                    tier: CleanTier::Green,
                    id: "browser_cache".to_string(),
                    name: "浏览器网页缓存".to_string(),
                    desc: "仅清理 ~/.cache 下浏览器临时缓存，不影响登录态与书签".to_string(),
                    bytes: browser_b,
                    path: home.join(".cache"),
                    needs_sudo: false,
                });
            }
            g.sort_by(|a, b| b.bytes.cmp(&a.bytes));
            g
        });

        let h_yellow = s.spawn(|| {
            let mut y = Vec::new();
            let dev_specs = [
                ("uv_cache", "Python uv 包缓存", "清理 ~/.cache/uv，下次安装依赖时按需重新下载", home.join(".cache/uv")),
                ("pip_cache", "Python pip 缓存", "清理 ~/.cache/pip 下载缓存", home.join(".cache/pip")),
                ("go_build", "Go 编译构建缓存", "清理 ~/.cache/go-build 编译中间缓存", home.join(".cache/go-build")),
                ("npm_cache", "Node npm 缓存", "清理 ~/.npm/_cacache 下载缓存", home.join(".npm/_cacache")),
                ("cargo_cache", "Rust Cargo 源码与包缓存", "清理 ~/.cargo/registry/cache 与 src，不影响已编译程序", home.join(".cargo/registry")),
            ];
            for (rid, name, desc, p) in dev_specs {
                let b = crate::fast_scanner::subtree_allocated_bytes(&p, None);
                if b >= 20 * 1024 * 1024 {
                    y.push(CleanItem {
                        tier: CleanTier::Yellow,
                        id: rid.to_string(),
                        name: name.to_string(),
                        desc: desc.to_string(),
                        bytes: b,
                        path: p,
                        needs_sudo: false,
                    });
                }
            }
            for hit in crate::fast_scanner::fast_scan_project_builds(
                &home.join("projects"),
                100 * 1024 * 1024,
            ) {
                let rel = hit.path.to_string_lossy().replace(&home_str, "~");
                y.push(CleanItem {
                    tier: CleanTier::Yellow,
                    id: format!("proj_build:{}", hit.path.display()),
                    name: format!("构建产物：{}", rel),
                    desc: format!("开发构建/依赖目录（距上次修改 {} 天，可随时重新构建）", hit.age_days),
                    bytes: hit.bytes,
                    path: hit.parent,
                    needs_sudo: false,
                });
            }
            y.sort_by(|a, b| b.bytes.cmp(&a.bytes));
            y
        });

        let h_red = s.spawn(|| {
            let mut r = Vec::new();
            for hit in crate::fast_scanner::fast_scan_large_files(
                &large_root,
                150 * 1024 * 1024,
                40,
            ) {
                let rel = hit.path.to_string_lossy().replace(&home_str, "~");
                r.push(CleanItem {
                    tier: CleanTier::Red,
                    id: format!("large_file:{}", hit.path.display()),
                    name: hit.name,
                    desc: rel,
                    bytes: hit.bytes,
                    path: hit.parent,
                    needs_sudo: false,
                });
            }
            r
        });

        if let Ok(g) = h_green.join() {
            green = g;
        }
        if let Ok(y) = h_yellow.join() {
            yellow = y;
        }
        if let Ok(r) = h_red.join() {
            red = r;
        }
    });

    green.extend(yellow);
    green.extend(red);
    green
}

impl StoragePanelState {
    pub fn open(&mut self, target_opt: Option<PathBuf>) -> Task<StorageMsg> {
        self.disks = list_disks();
        self.sys = load_system_overview();
        self.initialized = true;

        let target_mp = match target_opt {
            Some(ref p) => {
                self.tab = StorageTab::Overview;
                resolve_mount_point(&self.disks, p)
            }
            None => self.selected_disk.clone(),
        };
        self.select_disk(target_mp, false)
    }

    fn trigger_clean_scan(&mut self) -> Task<StorageMsg> {
        if self.clean_scanning {
            return Task::none();
        }
        self.clean_scanning = true;
        let lroot = self.large_scan_root.clone();
        Task::perform(
            async move {
                tokio::task::spawn_blocking(move || run_cleaner_scan(lroot))
                    .await
                    .unwrap_or_default()
            },
            StorageMsg::CleanLoaded,
        )
    }

    fn disk_root_scan_dir(mp: &StdPath) -> PathBuf {
        if mp == StdPath::new("/") {
            crate::home_dir()
        } else {
            mp.to_path_buf()
        }
    }

    pub fn select_disk(&mut self, mp: PathBuf, force_refresh: bool) -> Task<StorageMsg> {
        self.selected_disk = mp.clone();
        let root_dir = Self::disk_root_scan_dir(&mp);
        self.scan_dir(root_dir, force_refresh)
    }

    pub fn scan_dir(&mut self, dir: PathBuf, force_refresh: bool) -> Task<StorageMsg> {
        self.browse_dir = dir.clone();
        if !force_refresh {
            if let Some(cached) = self.cache.get(&dir) {
                self.disk_dirs = cached.clone();
                self.scanning = false;
                return Task::none();
            }
            // SWR: load disk cache immediately for 0ms perceived latency, then silently revalidate if stale
            if let Some((ts, disk_cached)) = crate::fast_scanner::load_dir_cache(&dir) {
                let mapped: Vec<DirUsage> = disk_cached
                    .into_iter()
                    .enumerate()
                    .map(|(idx, e)| DirUsage {
                        name: e.name,
                        path: e.path,
                        bytes: e.bytes,
                        color_idx: idx,
                        is_dir: e.is_dir,
                    })
                    .collect();
                self.disk_dirs = mapped.clone();
                self.cache.insert(dir.clone(), mapped);
                self.scanning = false;
                let age = crate::fast_scanner::now_unix_secs().saturating_sub(ts);
                if age < 120 {
                    return Task::none();
                }
                // Stale (>2 min): revalidate silently in background without blanking UI
                return Task::perform(
                    async move {
                        let dirs = tokio::task::spawn_blocking({
                            let p = dir.clone();
                            move || analyze_dir_children(&p)
                        })
                        .await
                        .unwrap_or_default();
                        (dir, dirs)
                    },
                    |(dir, dirs)| StorageMsg::DirsLoaded(dir, dirs),
                );
            }
        }
        self.disk_dirs.clear();
        self.scanning = true;
        Task::perform(
            async move {
                let dirs = tokio::task::spawn_blocking({
                    let p = dir.clone();
                    move || analyze_dir_children(&p)
                })
                .await
                .unwrap_or_default();
                (dir, dirs)
            },
            |(dir, dirs)| StorageMsg::DirsLoaded(dir, dirs),
        )
    }

    pub fn update(&mut self, msg: StorageMsg) -> (Task<StorageMsg>, Option<PathBuf>, bool) {
        match msg {
            StorageMsg::SwitchTab(t) => {
                self.tab = t;
                if matches!(t, StorageTab::SmartClean | StorageTab::LargeFiles)
                    && !self.clean_loaded
                    && !self.clean_scanning
                {
                    return (self.trigger_clean_scan(), None, false);
                }
                (Task::none(), None, false)
            }
            StorageMsg::SelectDisk(mp) => (self.select_disk(mp, false), None, false),
            StorageMsg::DrillIntoDir(dir) => (self.scan_dir(dir, false), None, false),
            StorageMsg::DrillUp => {
                let root = Self::disk_root_scan_dir(&self.selected_disk);
                let next = if self.browse_dir != root {
                    self.browse_dir
                        .parent()
                        .map(|p| p.to_path_buf())
                        .filter(|p| p.starts_with(&root))
                        .unwrap_or(root)
                } else {
                    root
                };
                (self.scan_dir(next, false), None, false)
            }
            StorageMsg::Refresh => {
                self.disks = list_disks();
                self.sys = load_system_overview();
                if self.tab == StorageTab::Overview {
                    let dir = self.browse_dir.clone();
                    self.cache.remove(&dir);
                    (self.scan_dir(dir, true), None, false)
                } else {
                    self.clean_banner = None;
                    (self.trigger_clean_scan(), None, false)
                }
            }
            StorageMsg::ScanClean => {
                self.clean_banner = None;
                (self.trigger_clean_scan(), None, false)
            }
            StorageMsg::CleanLoaded(items) => {
                self.clean_selected.clear();
                for it in &items {
                    if it.tier == CleanTier::Green {
                        self.clean_selected.insert(it.id.clone());
                    }
                }
                self.clean_items = items;
                self.clean_loaded = true;
                self.clean_scanning = false;
                (Task::none(), None, false)
            }
            StorageMsg::ToggleCleanItem(id, checked) => {
                if checked {
                    self.clean_selected.insert(id);
                } else {
                    self.clean_selected.remove(&id);
                }
                (Task::none(), None, false)
            }
            StorageMsg::SelectAllGreen => {
                self.clean_selected.clear();
                for it in &self.clean_items {
                    if it.tier == CleanTier::Green {
                        self.clean_selected.insert(it.id.clone());
                    }
                }
                (Task::none(), None, false)
            }
            StorageMsg::ClearCleanSelection => {
                self.clean_selected.clear();
                (Task::none(), None, false)
            }
            StorageMsg::DismissBanner => {
                self.clean_banner = None;
                (Task::none(), None, false)
            }
            StorageMsg::RunCleanSelected => {
                let ids: Vec<String> = self
                    .clean_items
                    .iter()
                    .filter(|it| {
                        it.tier != CleanTier::Red && self.clean_selected.contains(&it.id)
                    })
                    .map(|it| it.id.clone())
                    .collect();
                if ids.is_empty() {
                    self.clean_banner = Some("请先勾选至少一项要清理的缓存或构建目录".to_string());
                    return (Task::none(), None, false);
                }
                let needs_sudo = self
                    .clean_items
                    .iter()
                    .any(|it| it.needs_sudo && self.clean_selected.contains(&it.id));
                let est_bytes: u64 = self
                    .clean_items
                    .iter()
                    .filter(|it| self.clean_selected.contains(&it.id))
                    .map(|it| it.bytes)
                    .sum();

                if needs_sudo {
                    let quoted: Vec<String> = ids
                        .iter()
                        .map(|s| format!("'{}'", s.replace('\'', "")))
                        .collect();
                    let script = format!(
                        "echo '=== COSMIC 智能存储清理（预计释放 {}）==='; \
                         ~/.local/bin/cosmic-storage-cleaner clean {}; \
                         echo ''; echo '清理完毕，按回车关闭窗口后在界面点「刷新统计」即可更新空间...'; read -r",
                        format_bytes_binary(est_bytes),
                        quoted.join(" ")
                    );
                    let _ = Command::new("cosmic-term")
                        .args(["-e", "bash", "-lc", &script])
                        .spawn();
                    self.clean_banner = Some(format!(
                        "已打开终端执行含系统项的清理（预计释放 {}），完成后点「刷新统计」查看最新空间",
                        format_bytes_binary(est_bytes)
                    ));
                    return (Task::none(), None, false);
                }

                self.clean_busy = true;
                self.clean_banner = Some(format!(
                    "正在后台安全清理 {} 项（预计释放 {}）…",
                    ids.len(),
                    format_bytes_binary(est_bytes)
                ));
                let cleaner = crate::home_dir().join(".local/bin/cosmic-storage-cleaner");
                return (
                    Task::perform(
                        async move {
                            tokio::task::spawn_blocking(move || {
                                let out = Command::new(&cleaner)
                                    .arg("clean")
                                    .args(&ids)
                                    .output()
                                    .map_err(|e| format!("无法调用清理引擎：{}", e))?;
                                if out.status.success() {
                                    Ok(format!(
                                        "清理完成！已释放约 {}",
                                        format_bytes_binary(est_bytes)
                                    ))
                                } else {
                                    let err = String::from_utf8_lossy(&out.stderr);
                                    Err(format!("清理未完全成功：{}", err.trim()))
                                }
                            })
                            .await
                            .unwrap_or_else(|e| Err(e.to_string()))
                        },
                        StorageMsg::CleanFinished,
                    ),
                    None,
                    false,
                );
            }
            StorageMsg::TrashLargeFile(id) => {
                let cleaner = crate::home_dir().join(".local/bin/cosmic-storage-cleaner");
                self.clean_busy = true;
                return (
                    Task::perform(
                        async move {
                            tokio::task::spawn_blocking(move || {
                                let out = Command::new(&cleaner)
                                    .args(["clean", &id])
                                    .output()
                                    .map_err(|e| format!("无法移入回收站：{}", e))?;
                                if out.status.success() {
                                    Ok("已将该大文件安全移入系统回收站（如需彻底释放，请清空回收站）".to_string())
                                } else {
                                    Err("移入回收站失败".to_string())
                                }
                            })
                            .await
                            .unwrap_or_else(|e| Err(e.to_string()))
                        },
                        StorageMsg::CleanFinished,
                    ),
                    None,
                    false,
                );
            }
            StorageMsg::SetLargeFilter(f) => {
                self.large_filter = f;
                (Task::none(), None, false)
            }
            StorageMsg::SetLargeRoot(root) => {
                self.large_scan_root = root;
                self.clean_banner = None;
                (self.trigger_clean_scan(), None, false)
            }
            StorageMsg::CleanFinished(res) => {
                self.clean_busy = false;
                self.disks = list_disks();
                self.clean_banner = Some(match res {
                    Ok(m) => format!("✓ {}", m),
                    Err(e) => format!("⚠ {}", e),
                });
                return (self.trigger_clean_scan(), None, false);
            }
            StorageMsg::DirsLoaded(dir, dirs) => {
                self.cache.insert(dir.clone(), dirs.clone());
                if self.browse_dir == dir {
                    self.disk_dirs = dirs;
                    self.scanning = false;
                }
                (Task::none(), None, false)
            }
            StorageMsg::OpenPath(p) => (Task::none(), Some(p), false),
            StorageMsg::BackToFiles => (Task::none(), None, true),
        }
    }

    pub fn view<'a, M: Clone + 'static>(
        &'a self,
        map_msg: fn(StorageMsg) -> M,
    ) -> Element<'a, M> {
        let total_all: u64 = self.disks.iter().map(|d| d.total).sum();
        let used_all: u64 = self.disks.iter().map(|d| d.used).sum();
        let avail_all: u64 = self.disks.iter().map(|d| d.avail).sum();
        let all_ratio = if total_all > 0 {
            (used_all as f32 / total_all as f32).clamp(0.0, 1.0)
        } else {
            0.0
        };
        let all_pct = (all_ratio * 100.0).round() as u32;
        let mem_ratio = if self.sys.mem_total > 0 {
            (self.sys.mem_used as f32 / self.sys.mem_total as f32).clamp(0.0, 1.0)
        } else {
            0.0
        };
        let mem_pct = (mem_ratio * 100.0).round() as u32;

        let cleanable_count = self
            .clean_items
            .iter()
            .filter(|i| i.tier != CleanTier::Red)
            .count();
        let large_count = self
            .clean_items
            .iter()
            .filter(|i| i.tier == CleanTier::Red)
            .count();

        let seg_btn = |icon_name: &'static str, label: String, t: StorageTab| {
            let active = self.tab == t;
            button::custom(
                Row::new()
                    .spacing(6)
                    .align_y(Alignment::Center)
                    .push(icon::from_name(icon_name).size(14))
                    .push(text::caption(label)),
            )
            .padding([6, 13])
            .class(if active {
                cosmic::theme::Button::Suggested
            } else {
                cosmic::theme::Button::MenuItem
            })
            .on_press(map_msg(StorageMsg::SwitchTab(t)))
        };

        let segmented_tabs = container(
            Row::new()
                .spacing(4)
                .align_y(Alignment::Center)
                .push(seg_btn(
                    "drive-harddisk-symbolic",
                    "磁盘总览".to_string(),
                    StorageTab::Overview,
                ))
                .push(seg_btn(
                    "edit-clear-all-symbolic",
                    if cleanable_count > 0 {
                        format!("智能清理 ({})", cleanable_count)
                    } else {
                        "智能清理".to_string()
                    },
                    StorageTab::SmartClean,
                ))
                .push(seg_btn(
                    "find-location-symbolic",
                    if large_count > 0 {
                        format!("大文件雷达 ({})", large_count)
                    } else {
                        "大文件雷达".to_string()
                    },
                    StorageTab::LargeFiles,
                )),
        )
        .padding(3)
        .class(cosmic::theme::Container::Card);

        // Unified compact top header with integrated segmented control
        let top_header = Row::new()
            .spacing(12)
            .align_y(Alignment::Center)
            .push(icon::from_name("drive-harddisk-symbolic").size(22))
            .push(
                Column::new()
                    .spacing(1)
                    .push(text::title3("存储与系统仪表盘"))
                    .push(text::caption(format!(
                        "{} · {} 个存储卷",
                        self.sys.hostname,
                        self.disks.len()
                    ))),
            )
            .push(container(text::caption("")).width(Length::Fill))
            .push(segmented_tabs)
            .push(
                button::icon(icon::from_name("view-refresh-symbolic"))
                    .on_press(map_msg(StorageMsg::Refresh)),
            )
            .push(
                button::standard("返回文件")
                    .leading_icon(icon::from_name("go-previous-symbolic"))
                    .on_press(map_msg(StorageMsg::BackToFiles)),
            );

        let disk_accent = if all_pct >= 85 { ACCENT_RED } else { ACCENT_GOLD };
        let mem_accent = if mem_pct >= 85 { ACCENT_RED } else { ACCENT_CYAN };

        // Dashboard-style KPI cards with left accent bar + vivid metrics
        let kpi_sys = tinted_card(
            Row::new()
                .spacing(12)
                .align_y(Alignment::Center)
                .push(accent_strip_widget(ACCENT_VIOLET, 62.0))
                .push(
                    Column::new()
                        .spacing(4)
                        .width(Length::Fill)
                        .push(
                            Row::new()
                                .spacing(6)
                                .align_y(Alignment::Center)
                                .push(icon::from_name("computer-symbolic").size(14))
                                .push(text::caption("系统与处理器").width(Length::Fill))
                                .push(pill_badge(
                                    format!("{} 线程", self.sys.cpu_cores),
                                    ACCENT_VIOLET,
                                )),
                        )
                        .push(text::title3(&self.sys.os_name))
                        .push(text::caption(&self.sys.cpu_model)),
                ),
            ACCENT_VIOLET,
            10.0,
        )
        .padding([12, 14])
        .width(Length::Fill)
        .height(Length::Fixed(98.0));

        let kpi_mem = tinted_card(
            Row::new()
                .spacing(12)
                .align_y(Alignment::Center)
                .push(accent_strip_widget(mem_accent, 62.0))
                .push(
                    Column::new()
                        .spacing(5)
                        .width(Length::Fill)
                        .push(
                            Row::new()
                                .spacing(6)
                                .align_y(Alignment::Center)
                                .push(icon::from_name("preferences-system-symbolic").size(14))
                                .push(text::caption("内存占用").width(Length::Fill))
                                .push(pill_badge(format!("{}%", mem_pct), mem_accent)),
                        )
                        .push(
                            Row::new()
                                .spacing(6)
                                .align_y(Alignment::End)
                                .push(colored_text(
                                    format_bytes_binary(self.sys.mem_used),
                                    mem_accent,
                                    20.0,
                                ))
                                .push(text::caption(format!(
                                    "/ {}",
                                    format_bytes_binary(self.sys.mem_total)
                                ))),
                        )
                        .push(colored_bar_widget(mem_ratio, mem_accent, 8.0)),
                ),
            mem_accent,
            10.0,
        )
        .padding([12, 14])
        .width(Length::Fill)
        .height(Length::Fixed(98.0));

        let kpi_disk = tinted_card(
            Row::new()
                .spacing(12)
                .align_y(Alignment::Center)
                .push(accent_strip_widget(disk_accent, 62.0))
                .push(
                    Column::new()
                        .spacing(5)
                        .width(Length::Fill)
                        .push(
                            Row::new()
                                .spacing(6)
                                .align_y(Alignment::Center)
                                .push(icon::from_name("drive-harddisk-symbolic").size(14))
                                .push(text::caption("全机磁盘可用空间").width(Length::Fill))
                                .push(pill_badge(format!("已用 {}%", all_pct), disk_accent)),
                        )
                        .push(
                            Row::new()
                                .spacing(6)
                                .align_y(Alignment::End)
                                .push(colored_text(
                                    format_bytes_binary(avail_all),
                                    disk_accent,
                                    20.0,
                                ))
                                .push(text::caption(format!(
                                    "可用 / 共 {}",
                                    format_bytes_binary(total_all)
                                ))),
                        )
                        .push(colored_bar_widget(all_ratio, disk_accent, 8.0)),
                ),
            disk_accent,
            10.0,
        )
        .padding([12, 14])
        .width(Length::Fill)
        .height(Length::Fixed(98.0));

        let kpi_row = Row::new()
            .spacing(12)
            .push(kpi_sys)
            .push(kpi_mem)
            .push(kpi_disk);

        // Disk selector cards with active accent highlight
        let mut disk_tabs = Row::new().spacing(10).align_y(Alignment::Center);
        for d in &self.disks {
            let active = d.mount_point == self.selected_disk;
            let ratio = d.used_ratio();
            let pct = (ratio * 100.0).round() as u32;
            let bar_color = if pct >= 85 {
                ACCENT_RED
            } else if active {
                ACCENT_GOLD
            } else {
                ACCENT_CYAN
            };

            let card_inner = Column::new()
                .spacing(5)
                .width(Length::Fixed(204.0))
                .push(
                    Row::new()
                        .spacing(6)
                        .align_y(Alignment::Center)
                        .push(color_dot_color(bar_color))
                        .push(text::body(&d.label).width(Length::Fill))
                        .push(pill_badge(format!("{}%", pct), bar_color)),
                )
                .push(colored_bar_widget(ratio, bar_color, 5.5))
                .push(
                    Row::new()
                        .spacing(6)
                        .push(text::caption(&d.fs_type).width(Length::Fill))
                        .push(text::caption(format!(
                            "剩 {} / {}",
                            format_bytes_binary(d.avail),
                            format_bytes_binary(d.total)
                        ))),
                );

            let btn = button::custom(card_inner)
                .padding([9, 12])
                .class(if active {
                    cosmic::theme::Button::Standard
                } else {
                    cosmic::theme::Button::MenuItem
                })
                .on_press(map_msg(StorageMsg::SelectDisk(d.mount_point.clone())));

            let wrapped: Element<'a, M> = if active {
                tinted_card(btn, bar_color, 10.0).padding(1).into()
            } else {
                container(btn)
                    .class(cosmic::theme::Container::Card)
                    .padding(1)
                    .into()
            };
            disk_tabs = disk_tabs.push(wrapped);
        }

        let current_disk = self
            .disks
            .iter()
            .find(|d| d.mount_point == self.selected_disk)
            .or_else(|| self.disks.first());

        let detail_section: Element<'a, M> = if let Some(disk) = current_disk {
            let root_scan = Self::disk_root_scan_dir(&disk.mount_point);
            let is_drilled = self.browse_dir != root_scan && self.browse_dir.starts_with(&root_scan);
            let dir_sum_all: u64 = self.disk_dirs.iter().map(|d| d.bytes).sum();
            let top_sum: u64 = self.disk_dirs.iter().take(6).map(|d| d.bytes).sum();
            let other_used = if is_drilled {
                dir_sum_all.saturating_sub(top_sum)
            } else {
                disk.used.saturating_sub(top_sum)
            };

            let legend_row = |color: Color, name: &'static str, bytes: u64| {
                Row::new()
                    .spacing(8)
                    .align_y(Alignment::Center)
                    .push(color_dot_color(color))
                    .push(text::caption(name).width(Length::Fill))
                    .push(text::body(format_bytes_binary(bytes)))
            };

            let chart_widget = if is_drilled {
                let folder_title = self
                    .browse_dir
                    .file_name()
                    .map(|n| n.to_string_lossy().to_string())
                    .unwrap_or_else(|| self.browse_dir.display().to_string());
                pie_chart_dir_widget(&folder_title, dir_sum_all, &self.disk_dirs)
            } else {
                pie_chart_widget(disk, &self.disk_dirs)
            };

            let open_target = if is_drilled {
                self.browse_dir.clone()
            } else {
                disk.mount_point.clone()
            };

            let chart_card = container(
                Column::new()
                    .spacing(12)
                    .align_x(Alignment::Center)
                    .push(
                        Row::new()
                            .spacing(8)
                            .width(Length::Fill)
                            .align_y(Alignment::Center)
                            .push(accent_strip_widget(ACCENT_GOLD, 18.0))
                            .push(text::title4(&disk.label).width(Length::Fill))
                            .push(pill_badge(disk.fs_type.clone(), ACCENT_CYAN)),
                    )
                    .push(chart_widget)
                    .push(
                        Column::new()
                            .spacing(6)
                            .width(Length::Fill)
                            .push(legend_row(
                                SLICE_COLORS[0],
                                if is_drilled { "当前 Top 6 合计" } else { "Top 6 大目录合计" },
                                top_sum,
                            ))
                            .push(legend_row(
                                OTHER_SLICE_COLOR,
                                if is_drilled { "本目录其余项" } else { "系统 / 其他已用" },
                                other_used,
                            ))
                            .push(legend_row(FREE_SLICE_COLOR, "分区可用剩余空间", disk.avail)),
                    )
                    .push(divider::horizontal::light())
                    .push(text::caption(format!(
                        "{}  →  {}",
                        disk.device,
                        if is_drilled {
                            self.browse_dir.display().to_string()
                        } else {
                            disk.mount_point.display().to_string()
                        }
                    )))
                    .push(
                        button::suggested(if is_drilled {
                            "在文件视图打开当前目录"
                        } else {
                            "打开该磁盘目录"
                        })
                        .leading_icon(icon::from_name("folder-open-symbolic"))
                        .on_press(map_msg(StorageMsg::OpenPath(open_target)))
                        .width(Length::Fill),
                    ),
            )
            .class(cosmic::theme::Container::Card)
            .padding(18)
            .width(Length::Fixed(336.0))
            .height(Length::Fill);

            // Breadcrumb bar for directory drill-down
            let root_label = if disk.mount_point == StdPath::new("/") {
                "主目录".to_string()
            } else {
                disk.label.clone()
            };
            let mut crumbs = Row::new().spacing(4).align_y(Alignment::Center).push(
                button::custom(text::caption(root_label))
                    .padding([3, 8])
                    .class(if !is_drilled {
                        cosmic::theme::Button::Suggested
                    } else {
                        cosmic::theme::Button::Standard
                    })
                    .on_press(map_msg(StorageMsg::DrillIntoDir(root_scan.clone()))),
            );
            if let Ok(rel) = self.browse_dir.strip_prefix(&root_scan) {
                let mut acc = root_scan.clone();
                let comps: Vec<_> = rel.components().collect();
                let last_idx = comps.len().saturating_sub(1);
                for (i, comp) in comps.into_iter().enumerate() {
                    acc = acc.join(comp.as_os_str());
                    let seg_name = comp.as_os_str().to_string_lossy().to_string();
                    let target_path = acc.clone();
                    crumbs = crumbs.push(text::caption("›")).push(
                        button::custom(text::caption(seg_name))
                            .padding([3, 8])
                            .class(if i == last_idx {
                                cosmic::theme::Button::Suggested
                            } else {
                                cosmic::theme::Button::Standard
                            })
                            .on_press(map_msg(StorageMsg::DrillIntoDir(target_path))),
                    );
                }
            }

            let mut dir_header = Row::new()
                .spacing(8)
                .align_y(Alignment::Center)
                .push(accent_strip_widget(ACCENT_CYAN, 18.0))
                .push(scrollable::horizontal(crumbs).width(Length::Fill));
            if is_drilled {
                dir_header = dir_header.push(
                    button::standard("返回上级")
                        .leading_icon(icon::from_name("go-up-symbolic"))
                        .padding([4, 10])
                        .on_press(map_msg(StorageMsg::DrillUp)),
                );
            } else {
                dir_header = dir_header.push(text::caption("点击文件夹可逐层下钻"));
            }

            let mut dir_list = Column::new()
                .spacing(6)
                .push(dir_header)
                .push(divider::horizontal::light());

            if self.scanning {
                dir_list = dir_list.push(empty_state_view(
                    "system-search-symbolic",
                    "正在后台统计目录空间占用",
                    "统计完成后将按真实占盘体积从大到小排列",
                ));
            } else if self.disk_dirs.is_empty() {
                dir_list = dir_list.push(empty_state_view(
                    "folder-symbolic",
                    "当前目录为空或无权限读取",
                    "点击「返回上级」或右上角刷新重试",
                ));
            } else {
                let max_bytes = self
                    .disk_dirs
                    .first()
                    .map(|d| d.bytes)
                    .unwrap_or(1)
                    .max(1) as f32;
                let pct_base = if is_drilled && dir_sum_all > 0 {
                    dir_sum_all as f64
                } else {
                    disk.total.max(1) as f64
                };
                for d in &self.disk_dirs {
                    let pct = (d.bytes as f64 / pct_base) * 100.0;
                    let bar_ratio = (d.bytes as f32 / max_bytes).clamp(0.02, 1.0);
                    let slice_color = SLICE_COLORS[d.color_idx % SLICE_COLORS.len()];
                    let item_icon = if d.is_dir {
                        "folder-symbolic"
                    } else {
                        large_file_icon(&d.name)
                    };
                    let click_msg = if d.is_dir {
                        map_msg(StorageMsg::DrillIntoDir(d.path.clone()))
                    } else {
                        map_msg(StorageMsg::OpenPath(self.browse_dir.clone()))
                    };

                    let mut title_row = Row::new()
                        .spacing(8)
                        .align_y(Alignment::Center)
                        .push(color_dot_widget(d.color_idx))
                        .push(icon::from_name(item_icon).size(15))
                        .push(text::body(&d.name).width(Length::Fill))
                        .push(text::body(format_bytes_binary(d.bytes)))
                        .push(pill_badge(format!("{:.1}%", pct), slice_color));
                    if d.is_dir {
                        title_row = title_row.push(text::caption("›"));
                    }

                    let main_btn = button::custom(
                        Column::new()
                            .spacing(6)
                            .push(title_row)
                            .push(colored_bar_widget(bar_ratio, slice_color, 6.5)),
                    )
                    .width(Length::Fill)
                    .padding([8, 10])
                    .class(cosmic::theme::Button::MenuItem)
                    .on_press(click_msg);

                    let row_wrap = Row::new()
                        .spacing(6)
                        .align_y(Alignment::Center)
                        .push(main_btn)
                        .push(
                            button::icon(icon::from_name("folder-open-symbolic"))
                                .extra_small()
                                .on_press(map_msg(StorageMsg::OpenPath(if d.is_dir {
                                    d.path.clone()
                                } else {
                                    self.browse_dir.clone()
                                }))),
                        );
                    dir_list = dir_list.push(row_wrap);
                }
            }

            let dirs_card = container(scrollable(dir_list).height(Length::Fill))
                .class(cosmic::theme::Container::Card)
                .padding(18)
                .width(Length::Fill)
                .height(Length::Fill);

            Row::new()
                .spacing(14)
                .height(Length::Fill)
                .push(chart_card)
                .push(dirs_card)
                .into()
        } else {
            empty_state_view(
                "drive-harddisk-symbolic",
                "未检测到磁盘信息",
                "请点击右上角刷新按钮重试",
            )
        };

        let body: Element<'a, M> = match self.tab {
            StorageTab::Overview => Column::new()
                .spacing(12)
                .height(Length::Fill)
                .push(kpi_row)
                .push(scrollable::horizontal(disk_tabs))
                .push(detail_section)
                .into(),
            StorageTab::SmartClean => self.view_smart_clean(map_msg),
            StorageTab::LargeFiles => self.view_large_files(map_msg),
        };

        let root = Column::new()
            .spacing(12)
            .padding(16)
            .height(Length::Fill)
            .push(top_header)
            .push(body);

        container(root).width(Length::Fill).height(Length::Fill).into()
    }

    fn view_smart_clean<'a, M: Clone + 'static>(
        &'a self,
        map_msg: fn(StorageMsg) -> M,
    ) -> Element<'a, M> {
        let green_items: Vec<&CleanItem> = self
            .clean_items
            .iter()
            .filter(|i| i.tier == CleanTier::Green)
            .collect();
        let yellow_items: Vec<&CleanItem> = self
            .clean_items
            .iter()
            .filter(|i| i.tier == CleanTier::Yellow)
            .collect();

        let green_total: u64 = green_items.iter().map(|i| i.bytes).sum();
        let yellow_total: u64 = yellow_items.iter().map(|i| i.bytes).sum();
        let all_clean_total = green_total.saturating_add(yellow_total).max(1) as f32;

        let selected_bytes: u64 = self
            .clean_items
            .iter()
            .filter(|i| i.tier != CleanTier::Red && self.clean_selected.contains(&i.id))
            .map(|i| i.bytes)
            .sum();
        let selected_count = self
            .clean_items
            .iter()
            .filter(|i| i.tier != CleanTier::Red && self.clean_selected.contains(&i.id))
            .count();

        let hero_accent = if selected_bytes > 0 {
            ACCENT_GREEN
        } else {
            ACCENT_CYAN
        };

        let mut clean_action_btn = button::destructive(if self.clean_busy {
            "清理中…".to_string()
        } else {
            format!("清理选中 ({})", selected_count)
        })
        .padding([8, 16]);
        if selected_count > 0 && !self.clean_busy {
            clean_action_btn = clean_action_btn.on_press(map_msg(StorageMsg::RunCleanSelected));
        }

        let summary_card = tinted_card(
            Column::new()
                .spacing(10)
                .push(
                    Row::new()
                        .spacing(14)
                        .align_y(Alignment::Center)
                        .push(accent_strip_widget(hero_accent, 54.0))
                        .push(
                            Column::new()
                                .spacing(3)
                                .width(Length::Fill)
                                .push(text::caption("当前已勾选预计可释放空间"))
                                .push(
                                    Row::new()
                                        .spacing(10)
                                        .align_y(Alignment::Center)
                                        .push(colored_text(
                                            format_bytes_binary(selected_bytes),
                                            hero_accent,
                                            26.0,
                                        ))
                                        .push(pill_badge(
                                            format!("绿灯安全 {}", format_bytes_binary(green_total)),
                                            ACCENT_GREEN,
                                        ))
                                        .push(pill_badge(
                                            format!("黄灯开发 {}", format_bytes_binary(yellow_total)),
                                            ACCENT_AMBER,
                                        )),
                                ),
                        )
                        .push(
                            button::standard("仅选安全项")
                                .padding([7, 12])
                                .on_press(map_msg(StorageMsg::SelectAllGreen)),
                        )
                        .push(
                            button::standard("清空勾选")
                                .padding([7, 12])
                                .on_press(map_msg(StorageMsg::ClearCleanSelection)),
                        )
                        .push(clean_action_btn),
                )
                .push(stacked_bar_widget(
                    vec![
                        (ACCENT_GREEN, green_total as f32 / all_clean_total),
                        (ACCENT_AMBER, yellow_total as f32 / all_clean_total),
                    ],
                    8.0,
                )),
            hero_accent,
            10.0,
        )
        .padding(16)
        .width(Length::Fill);

        let mut list = Column::new().spacing(14).padding([2, 2]);
        if self.clean_scanning {
            list = list.push(empty_state_view(
                "system-search-symbolic",
                "正在后台深度扫描缓存与项目构建产物",
                "正在统计 pacman 缓存、系统日志、开发依赖与 ~/projects 构建目录…",
            ));
        } else {
            let build_group = |title: String,
                               total_bytes: u64,
                               accent: Color,
                               items: Vec<&'a CleanItem>| {
                let mut col = Column::new().spacing(7).push(
                    Row::new()
                        .spacing(8)
                        .align_y(Alignment::Center)
                        .push(accent_strip_widget(accent, 18.0))
                        .push(text::title4(title).width(Length::Fill))
                        .push(pill_badge(format_bytes_binary(total_bytes), accent)),
                );
                if items.is_empty() {
                    col = col.push(
                        container(text::caption("✓ 当前分组非常干净，暂无待清理项目"))
                            .class(cosmic::theme::Container::Card)
                            .padding([12, 16])
                            .width(Length::Fill),
                    );
                } else {
                    let max_b = items.iter().map(|i| i.bytes).max().unwrap_or(1).max(1) as f32;
                    for it in items {
                        let checked = self.clean_selected.contains(&it.id);
                        let id_for_toggle = it.id.clone();
                        let ratio = (it.bytes as f32 / max_b).clamp(0.03, 1.0);

                        let mut title_row = Row::new()
                            .spacing(8)
                            .align_y(Alignment::Center)
                            .push(text::body(&it.name));
                        if it.needs_sudo {
                            title_row = title_row.push(pill_badge(
                                "需管理员".to_string(),
                                ACCENT_AMBER,
                            ));
                        }

                        let row = Row::new()
                            .spacing(12)
                            .align_y(Alignment::Center)
                            .push(
                                checkbox(checked).on_toggle(move |v| {
                                    map_msg(StorageMsg::ToggleCleanItem(id_for_toggle.clone(), v))
                                }),
                            )
                            .push(
                                Column::new()
                                    .spacing(4)
                                    .width(Length::Fill)
                                    .push(title_row)
                                    .push(text::caption(&it.desc))
                                    .push(colored_bar_widget(ratio, accent, 5.0)),
                            )
                            .push(colored_text(format_bytes_binary(it.bytes), accent, 15.0))
                            .push(
                                button::icon(icon::from_name("folder-open-symbolic"))
                                    .extra_small()
                                    .on_press(map_msg(StorageMsg::OpenPath(it.path.clone()))),
                            );

                        let card: Element<'a, M> = if checked {
                            tinted_card(row, accent, 8.0)
                                .padding([10, 14])
                                .width(Length::Fill)
                                .into()
                        } else {
                            container(row)
                                .class(cosmic::theme::Container::Card)
                                .padding([10, 14])
                                .width(Length::Fill)
                                .into()
                        };
                        col = col.push(card);
                    }
                }
                col
            };

            list = list
                .push(build_group(
                    format!("安全清理 · 零副作用（{} 项）", green_items.len()),
                    green_total,
                    ACCENT_GREEN,
                    green_items,
                ))
                .push(build_group(
                    format!("开发缓存与项目构建目录 · 可随时重建（{} 项）", yellow_items.len()),
                    yellow_total,
                    ACCENT_AMBER,
                    yellow_items,
                ));
        }

        let mut col = Column::new().spacing(10).height(Length::Fill).push(summary_card);
        if let Some(ref b) = self.clean_banner {
            col = col.push(semantic_banner(b.clone(), map_msg(StorageMsg::DismissBanner)));
        }
        col = col.push(scrollable(list).height(Length::Fill).width(Length::Fill));
        col.into()
    }

    fn view_large_files<'a, M: Clone + 'static>(
        &'a self,
        map_msg: fn(StorageMsg) -> M,
    ) -> Element<'a, M> {
        let all_red: Vec<&CleanItem> = self
            .clean_items
            .iter()
            .filter(|i| i.tier == CleanTier::Red)
            .collect();
        let red_items: Vec<&CleanItem> = all_red
            .iter()
            .copied()
            .filter(|i| self.large_filter.matches(&i.name))
            .collect();
        let red_total: u64 = red_items.iter().map(|i| i.bytes).sum();

        let home = crate::home_dir();
        let mut scope_row = Row::new()
            .spacing(6)
            .align_y(Alignment::Center)
            .push(text::caption("扫描范围："))
            .push(
                button::custom(text::caption("主目录 (~)"))
                    .padding([4, 10])
                    .class(if self.large_scan_root == home {
                        cosmic::theme::Button::Suggested
                    } else {
                        cosmic::theme::Button::Standard
                    })
                    .on_press(map_msg(StorageMsg::SetLargeRoot(home.clone()))),
            );
        for d in &self.disks {
            if d.mount_point == StdPath::new("/") {
                continue;
            }
            let active = self.large_scan_root == d.mount_point;
            scope_row = scope_row.push(
                button::custom(text::caption(&d.label))
                    .padding([4, 10])
                    .class(if active {
                        cosmic::theme::Button::Suggested
                    } else {
                        cosmic::theme::Button::Standard
                    })
                    .on_press(map_msg(StorageMsg::SetLargeRoot(d.mount_point.clone()))),
            );
        }

        let type_btn = |label: &'static str, f: LargeFileFilter| {
            let cnt = all_red.iter().filter(|i| f.matches(&i.name)).count();
            button::custom(text::caption(format!("{} ({})", label, cnt)))
                .padding([4, 10])
                .class(if self.large_filter == f {
                    cosmic::theme::Button::Suggested
                } else {
                    cosmic::theme::Button::Standard
                })
                .on_press(map_msg(StorageMsg::SetLargeFilter(f)))
        };
        let type_row = Row::new()
            .spacing(6)
            .align_y(Alignment::Center)
            .push(type_btn("全部", LargeFileFilter::All))
            .push(type_btn("视频", LargeFileFilter::Video))
            .push(type_btn("压缩包", LargeFileFilter::Archive))
            .push(type_btn("镜像", LargeFileFilter::DiskImage))
            .push(type_btn("模型", LargeFileFilter::Model))
            .push(type_btn("其他", LargeFileFilter::Other));

        let filter_bar = Row::new()
            .spacing(12)
            .align_y(Alignment::Center)
            .push(scrollable::horizontal(scope_row).width(Length::Fill))
            .push(scrollable::horizontal(type_row));

        let header_card = tinted_card(
            Column::new()
                .spacing(10)
                .push(
                    Row::new()
                        .spacing(12)
                        .align_y(Alignment::Center)
                        .push(accent_strip_widget(ACCENT_RED, 44.0))
                        .push(
                            Column::new()
                                .spacing(3)
                                .width(Length::Fill)
                                .push(
                                    Row::new()
                                        .spacing(8)
                                        .align_y(Alignment::Center)
                                        .push(text::title4(format!(
                                            "大文件雷达 · 当前匹配 {} 项",
                                            red_items.len()
                                        )))
                                        .push(pill_badge("> 150 MB 真实占盘".to_string(), ACCENT_RED)),
                                )
                                .push(text::caption(
                                    "绝不会自动删除任何大文件：支持切换数据/外接盘扫描与按类型筛选",
                                )),
                        )
                        .push(colored_text(
                            format_bytes_binary(red_total),
                            ACCENT_RED,
                            22.0,
                        )),
                )
                .push(filter_bar),
            ACCENT_RED,
            10.0,
        )
        .padding([12, 16])
        .width(Length::Fill);

        let mut list = Column::new().spacing(8).padding([2, 2]);
        if self.clean_scanning {
            list = list.push(empty_state_view(
                "find-location-symbolic",
                "正在扫描目标路径超大文件",
                "正在按实际磁盘块占用排查 > 150 MB 的文件…",
            ));
        } else if red_items.is_empty() {
            list = list.push(empty_state_view(
                "emblem-ok-symbolic",
                "当前范围与类型下没有超过 150 MB 的大文件",
                "可切换其他文件类型或扫描范围查看",
            ));
        } else {
            let max_b = red_items.iter().map(|i| i.bytes).max().unwrap_or(1).max(1) as f32;
            for it in red_items {
                let ratio = (it.bytes as f32 / max_b).clamp(0.04, 1.0);
                let icon_name = large_file_icon(&it.name);
                let row = Row::new()
                    .spacing(12)
                    .align_y(Alignment::Center)
                    .push(icon::from_name(icon_name).size(22))
                    .push(
                        Column::new()
                            .spacing(4)
                            .width(Length::Fill)
                            .push(text::body(&it.name))
                            .push(text::caption(&it.desc))
                            .push(colored_bar_widget(ratio, ACCENT_RED, 5.5)),
                    )
                    .push(colored_text(format_bytes_binary(it.bytes), ACCENT_RED, 15.0))
                    .push(
                        button::standard("定位")
                            .padding([5, 10])
                            .on_press(map_msg(StorageMsg::OpenPath(it.path.clone()))),
                    )
                    .push(
                        button::destructive("移入回收站")
                            .padding([5, 10])
                            .on_press(map_msg(StorageMsg::TrashLargeFile(it.id.clone()))),
                    );
                list = list.push(
                    container(row)
                        .class(cosmic::theme::Container::Card)
                        .padding([10, 14])
                        .width(Length::Fill),
                );
            }
        }

        let mut col = Column::new().spacing(10).height(Length::Fill).push(header_card);
        if let Some(ref b) = self.clean_banner {
            col = col.push(semantic_banner(b.clone(), map_msg(StorageMsg::DismissBanner)));
        }
        col = col.push(scrollable(list).height(Length::Fill).width(Length::Fill));
        col.into()
    }
}

fn large_file_icon(name: &str) -> &'static str {
    let lower = name.to_lowercase();
    if lower.ends_with(".mp4")
        || lower.ends_with(".mkv")
        || lower.ends_with(".mov")
        || lower.ends_with(".avi")
        || lower.ends_with(".webm")
    {
        "video-x-generic-symbolic"
    } else if lower.ends_with(".zip")
        || lower.ends_with(".tar")
        || lower.ends_with(".gz")
        || lower.ends_with(".zst")
        || lower.ends_with(".7z")
        || lower.ends_with(".rar")
        || lower.ends_with(".xz")
    {
        "package-x-generic-symbolic"
    } else if lower.ends_with(".iso")
        || lower.ends_with(".img")
        || lower.ends_with(".qcow2")
        || lower.ends_with(".vdi")
        || lower.ends_with(".vmdk")
    {
        "drive-optical-symbolic"
    } else if lower.ends_with(".gguf")
        || lower.ends_with(".safetensors")
        || lower.ends_with(".pt")
        || lower.ends_with(".bin")
        || lower.ends_with(".onnx")
    {
        "application-x-executable-symbolic"
    } else {
        "document-open-symbolic"
    }
}

pub const ACCENT_GOLD: Color = Color::from_rgb(0.95, 0.76, 0.36);
pub const ACCENT_CYAN: Color = Color::from_rgb(0.32, 0.78, 0.96);
pub const ACCENT_GREEN: Color = Color::from_rgb(0.35, 0.84, 0.56);
pub const ACCENT_AMBER: Color = Color::from_rgb(0.96, 0.65, 0.28);
pub const ACCENT_RED: Color = Color::from_rgb(0.95, 0.44, 0.44);
pub const ACCENT_VIOLET: Color = Color::from_rgb(0.72, 0.55, 0.95);

pub const SLICE_COLORS: [Color; 8] = [
    ACCENT_GOLD,
    ACCENT_CYAN,
    ACCENT_RED,
    ACCENT_GREEN,
    ACCENT_VIOLET,
    ACCENT_AMBER,
    Color::from_rgb(0.35, 0.78, 0.72), // Mint Teal
    Color::from_rgb(0.86, 0.55, 0.72), // Rose Pink
];

pub fn colored_text<'a, M: 'a>(content: String, color: Color, size: f32) -> Element<'a, M> {
    text(content)
        .size(size)
        .class(cosmic::theme::Text::Color(color))
        .into()
}

pub fn pill_badge<'a, M: 'a>(label: String, color: Color) -> Element<'a, M> {
    container(
        text::caption(label).class(cosmic::theme::Text::Color(color)),
    )
    .padding([2, 8])
    .style(move |_theme| container::Style {
        background: Some(Color::from_rgba(color.r, color.g, color.b, 0.15).into()),
        border: Border {
            color: Color::from_rgba(color.r, color.g, color.b, 0.42),
            width: 1.0,
            radius: 999.0.into(),
        },
        ..Default::default()
    })
    .into()
}

pub fn tinted_card<'a, M: 'a>(
    content: impl Into<Element<'a, M>>,
    accent: Color,
    radius: f32,
) -> cosmic::widget::Container<'a, M, cosmic::Theme> {
    container(content).style(move |theme: &cosmic::Theme| {
        let c = theme.cosmic();
        let bg: Color = c.primary_container_color().into();
        container::Style {
            background: Some(bg.into()),
            border: Border {
                color: Color::from_rgba(accent.r, accent.g, accent.b, 0.32),
                width: 1.0,
                radius: radius.into(),
            },
            ..Default::default()
        }
    })
}

pub fn semantic_banner<'a, M: Clone + 'static>(
    msg: String,
    on_dismiss: M,
) -> Element<'a, M> {
    let accent = if msg.contains('⚠') || msg.contains("失败") || msg.contains("错误") {
        ACCENT_RED
    } else if msg.contains('✓') || msg.contains("完成") {
        ACCENT_GREEN
    } else {
        ACCENT_CYAN
    };
    tinted_card(
        Row::new()
            .spacing(10)
            .align_y(Alignment::Center)
            .push(accent_strip_widget(accent, 18.0))
            .push(text::caption(msg).width(Length::Fill))
            .push(
                button::icon(icon::from_name("window-close-symbolic"))
                    .extra_small()
                    .on_press(on_dismiss),
            ),
        accent,
        8.0,
    )
    .padding([8, 12])
    .width(Length::Fill)
    .into()
}

pub fn empty_state_view<'a, M: 'static>(
    icon_name: &'static str,
    title: &'static str,
    subtitle: &'static str,
) -> Element<'a, M> {
    container(
        Column::new()
            .spacing(8)
            .align_x(Alignment::Center)
            .push(icon::from_name(icon_name).size(36))
            .push(text::title4(title))
            .push(text::caption(subtitle)),
    )
    .width(Length::Fill)
    .padding([40, 24])
    .align_x(Alignment::Center)
    .into()
}

pub struct AccentStrip {
    pub color: Color,
}

impl<Message> canvas::Program<Message, cosmic::Theme, Renderer> for AccentStrip {
    type State = ();

    fn draw(
        &self,
        _state: &Self::State,
        renderer: &Renderer,
        _theme: &cosmic::Theme,
        bounds: Rectangle,
        _cursor: mouse::Cursor,
    ) -> Vec<Geometry<Renderer>> {
        let mut frame = Frame::new(renderer, bounds.size());
        let r = (bounds.width * 0.5).max(1.5);
        let p = Path::rounded_rectangle(Point::ORIGIN, bounds.size(), r.into());
        frame.fill(&p, self.color);
        vec![frame.into_geometry()]
    }
}

pub fn accent_strip_widget<'a, Message: 'a>(color: Color, height: f32) -> Element<'a, Message> {
    Canvas::new(AccentStrip { color })
        .width(Length::Fixed(4.0))
        .height(Length::Fixed(height))
        .into()
}

pub struct StackedBar {
    pub segments: Vec<(Color, f32)>,
}

impl<Message> canvas::Program<Message, cosmic::Theme, Renderer> for StackedBar {
    type State = ();

    fn draw(
        &self,
        _state: &Self::State,
        renderer: &Renderer,
        _theme: &cosmic::Theme,
        bounds: Rectangle,
        _cursor: mouse::Cursor,
    ) -> Vec<Geometry<Renderer>> {
        let mut frame = Frame::new(renderer, bounds.size());
        let r = (bounds.height * 0.5).max(2.0);
        let bg = Path::rounded_rectangle(Point::ORIGIN, bounds.size(), r.into());
        frame.fill(&bg, Color::from_rgba(1.0, 1.0, 1.0, 0.08));

        let gap = 2.0_f32;
        let mut x = 0.0_f32;
        for &(color, ratio) in &self.segments {
            if ratio <= 0.005 {
                continue;
            }
            let w = (bounds.width * ratio.clamp(0.0, 1.0) - gap).max(bounds.height);
            let avail_w = (bounds.width - x).max(0.0);
            if avail_w <= 1.0 {
                break;
            }
            let draw_w = w.min(avail_w);
            let seg = Path::rounded_rectangle(
                Point::new(x, 0.0),
                Size::new(draw_w, bounds.height),
                r.into(),
            );
            frame.fill(&seg, color);
            x += draw_w + gap;
        }
        vec![frame.into_geometry()]
    }
}

pub fn stacked_bar_widget<'a, Message: 'a>(
    segments: Vec<(Color, f32)>,
    height: f32,
) -> Element<'a, Message> {
    Canvas::new(StackedBar { segments })
        .width(Length::Fill)
        .height(Length::Fixed(height))
        .into()
}

pub const OTHER_SLICE_COLOR: Color = Color::from_rgba(0.72, 0.66, 0.54, 0.55);
pub const FREE_SLICE_COLOR: Color = Color::from_rgba(1.0, 1.0, 1.0, 0.10);

fn build_ring_sector(center: Point, inner_r: f32, outer_r: f32, start: f32, end: f32) -> Path {
    let sweep = (end - start).max(0.0);
    let steps = ((sweep / 0.04).ceil() as usize).max(8);
    Path::new(|b| {
        for i in 0..=steps {
            let a = start + sweep * (i as f32 / steps as f32);
            let p = Point::new(center.x + outer_r * a.cos(), center.y + outer_r * a.sin());
            if i == 0 {
                b.move_to(p);
            } else {
                b.line_to(p);
            }
        }
        for i in (0..=steps).rev() {
            let a = start + sweep * (i as f32 / steps as f32);
            let p = Point::new(center.x + inner_r * a.cos(), center.y + inner_r * a.sin());
            b.line_to(p);
        }
        b.close();
    })
}

pub struct DiskPieChart {
    pub used_bytes: u64,
    pub total_bytes: u64,
    pub slices: Vec<(Color, u64)>,
    pub center_pct: String,
    pub center_used: String,
    pub center_avail: String,
}

impl<Message> canvas::Program<Message, cosmic::Theme, Renderer> for DiskPieChart {
    type State = ();

    fn draw(
        &self,
        _state: &Self::State,
        renderer: &Renderer,
        theme: &cosmic::Theme,
        bounds: Rectangle,
        _cursor: mouse::Cursor,
    ) -> Vec<Geometry<Renderer>> {
        let mut frame = Frame::new(renderer, bounds.size());
        let center = Point::new(bounds.width * 0.5, bounds.height * 0.5);
        let outer_r = (bounds.width.min(bounds.height) * 0.5) - 8.0;
        if outer_r <= 24.0 {
            return vec![frame.into_geometry()];
        }
        let inner_r = outer_r * 0.64;
        let mid_r = (outer_r + inner_r) * 0.5;
        let ring_width = outer_r - inner_r;

        let cosmic_theme = theme.cosmic();
        let text_primary: Color = cosmic_theme.on_bg_color().into();
        let text_muted = Color::from_rgba(text_primary.r, text_primary.g, text_primary.b, 0.65);

        frame.stroke(
            &Path::circle(center, mid_r),
            Stroke::default()
                .with_width(ring_width)
                .with_color(FREE_SLICE_COLOR),
        );

        let total = self.total_bytes.max(1) as f64;
        let mut start_angle = -FRAC_PI_2;
        let gap = 0.024_f32;

        if self.slices.is_empty() {
            let used_angle = ((self.used_bytes as f64 / total).clamp(0.0, 1.0) as f32) * TAU;
            if used_angle > 0.01 {
                let sector = build_ring_sector(
                    center,
                    inner_r,
                    outer_r,
                    start_angle,
                    start_angle + used_angle,
                );
                frame.fill(&sector, SLICE_COLORS[0]);
            }
        } else {
            let mut segments: Vec<(Color, f32)> = Vec::new();
            let mut sum_slices = 0u64;
            for &(color, bytes) in &self.slices {
                if bytes == 0 {
                    continue;
                }
                sum_slices = sum_slices.saturating_add(bytes);
                let sweep = ((bytes as f64 / total).clamp(0.0, 1.0) as f32) * TAU;
                if sweep > 0.02 {
                    segments.push((color, sweep));
                }
            }
            if self.used_bytes > sum_slices {
                let rem = self.used_bytes - sum_slices;
                let sweep = ((rem as f64 / total).clamp(0.0, 1.0) as f32) * TAU;
                if sweep > 0.02 {
                    segments.push((OTHER_SLICE_COLOR, sweep));
                }
            }

            let seg_count = segments.len();
            for (color, sweep) in segments {
                let effective_gap = if seg_count > 1 && sweep > gap * 2.2 {
                    gap
                } else {
                    0.0
                };
                let s = start_angle + effective_gap * 0.5;
                let e = start_angle + sweep - effective_gap * 0.5;
                if e > s {
                    let sector = build_ring_sector(center, inner_r, outer_r, s, e);
                    frame.fill(&sector, color);
                }
                start_angle += sweep;
            }
        }

        frame.stroke(
            &Path::circle(center, inner_r - 3.0),
            Stroke::default().with_width(1.0).with_color(Color::from_rgba(
                text_primary.r,
                text_primary.g,
                text_primary.b,
                0.08,
            )),
        );

        frame.fill_text(Text {
            content: self.center_pct.clone(),
            position: Point::new(center.x, center.y - 18.0),
            color: text_primary,
            size: cosmic::iced::Pixels(28.0),
            align_x: cosmic::iced::alignment::Horizontal::Center.into(),
            align_y: cosmic::iced::alignment::Vertical::Center,
            ..Text::default()
        });
        frame.fill_text(Text {
            content: self.center_used.clone(),
            position: Point::new(center.x, center.y + 8.0),
            color: text_muted,
            size: cosmic::iced::Pixels(12.0),
            align_x: cosmic::iced::alignment::Horizontal::Center.into(),
            align_y: cosmic::iced::alignment::Vertical::Center,
            ..Text::default()
        });
        frame.fill_text(Text {
            content: self.center_avail.clone(),
            position: Point::new(center.x, center.y + 26.0),
            color: SLICE_COLORS[0],
            size: cosmic::iced::Pixels(11.5),
            align_x: cosmic::iced::alignment::Horizontal::Center.into(),
            align_y: cosmic::iced::alignment::Vertical::Center,
            ..Text::default()
        });

        vec![frame.into_geometry()]
    }
}

pub fn pie_chart_widget<'a, Message: 'a>(
    disk: &DiskInfo,
    dirs: &[DirUsage],
) -> Element<'a, Message> {
    let pct = (disk.used_ratio() * 100.0).round() as u32;
    let slices: Vec<(Color, u64)> = dirs
        .iter()
        .take(6)
        .map(|d| (SLICE_COLORS[d.color_idx % SLICE_COLORS.len()], d.bytes))
        .collect();

    let chart = DiskPieChart {
        used_bytes: disk.used,
        total_bytes: disk.total,
        slices,
        center_pct: format!("{}%", pct),
        center_used: format!(
            "{} / {}",
            format_bytes_binary(disk.used),
            format_bytes_binary(disk.total)
        ),
        center_avail: format!("可用 {}", format_bytes_binary(disk.avail)),
    };

    Canvas::new(chart)
        .width(Length::Fixed(230.0))
        .height(Length::Fixed(230.0))
        .into()
}

pub fn pie_chart_dir_widget<'a, Message: 'a>(
    folder_name: &str,
    dir_total: u64,
    dirs: &[DirUsage],
) -> Element<'a, Message> {
    let slices: Vec<(Color, u64)> = dirs
        .iter()
        .take(6)
        .map(|d| (SLICE_COLORS[d.color_idx % SLICE_COLORS.len()], d.bytes))
        .collect();
    let short_name: String = if folder_name.chars().count() > 12 {
        format!("{}…", folder_name.chars().take(11).collect::<String>())
    } else {
        folder_name.to_string()
    };

    let chart = DiskPieChart {
        used_bytes: dir_total,
        total_bytes: dir_total.max(1),
        slices,
        center_pct: format_bytes_binary(dir_total),
        center_used: short_name,
        center_avail: format!("{} 个子项", dirs.len()),
    };

    Canvas::new(chart)
        .width(Length::Fixed(230.0))
        .height(Length::Fixed(230.0))
        .into()
}

pub struct ColoredBar {
    pub ratio: f32,
    pub color: Color,
}

impl<Message> canvas::Program<Message, cosmic::Theme, Renderer> for ColoredBar {
    type State = ();

    fn draw(
        &self,
        _state: &Self::State,
        renderer: &Renderer,
        _theme: &cosmic::Theme,
        bounds: Rectangle,
        _cursor: mouse::Cursor,
    ) -> Vec<Geometry<Renderer>> {
        let mut frame = Frame::new(renderer, bounds.size());
        let r = (bounds.height * 0.5).max(1.5);
        let bg = Path::rounded_rectangle(Point::ORIGIN, bounds.size(), r.into());
        frame.fill(&bg, Color::from_rgba(1.0, 1.0, 1.0, 0.08));

        let fill_w = (bounds.width * self.ratio.clamp(0.0, 1.0)).max(bounds.height);
        if self.ratio > 0.0 {
            let fg = Path::rounded_rectangle(
                Point::ORIGIN,
                Size::new(fill_w.min(bounds.width), bounds.height),
                r.into(),
            );
            frame.fill(&fg, self.color);
        }
        vec![frame.into_geometry()]
    }
}

pub fn colored_bar_widget<'a, Message: 'a>(
    ratio: f32,
    color: Color,
    height: f32,
) -> Element<'a, Message> {
    Canvas::new(ColoredBar { ratio, color })
        .width(Length::Fill)
        .height(Length::Fixed(height))
        .into()
}

pub struct ColorDot(pub Color);

impl<Message> canvas::Program<Message, cosmic::Theme, Renderer> for ColorDot {
    type State = ();

    fn draw(
        &self,
        _state: &Self::State,
        renderer: &Renderer,
        _theme: &cosmic::Theme,
        bounds: Rectangle,
        _cursor: mouse::Cursor,
    ) -> Vec<Geometry<Renderer>> {
        let mut frame = Frame::new(renderer, bounds.size());
        let c = Point::new(bounds.width * 0.5, bounds.height * 0.5);
        let r = (bounds.width.min(bounds.height) * 0.5).max(3.0);
        frame.fill(&Path::circle(c, r), self.0);
        vec![frame.into_geometry()]
    }
}

pub fn color_dot_color<'a, Message: 'a>(color: Color) -> Element<'a, Message> {
    Canvas::new(ColorDot(color))
        .width(Length::Fixed(10.0))
        .height(Length::Fixed(10.0))
        .into()
}

pub fn color_dot_widget<'a, Message: 'a>(color_idx: usize) -> Element<'a, Message> {
    color_dot_color(SLICE_COLORS[color_idx % SLICE_COLORS.len()])
}
