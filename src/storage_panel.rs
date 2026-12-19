// Storage & System Overview Dashboard (Ring Pie Chart + Color-Coded Directory Ranking)

use cosmic::iced::mouse;
use cosmic::iced::widget::canvas::{self, Canvas, Frame, Geometry, Path, Stroke, Text};
use cosmic::iced::{Alignment, Color, Length, Point, Rectangle, Renderer, Size, Task};
use cosmic::widget::{button, container, divider, icon, scrollable, text, Column, Row};
use cosmic::Element;
use std::collections::HashMap;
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

#[derive(Debug, Clone)]
pub enum StorageMsg {
    SelectDisk(PathBuf),
    Refresh,
    DirsLoaded(PathBuf, Vec<DirUsage>),
    OpenPath(PathBuf),
    BackToFiles,
}

pub struct StoragePanelState {
    pub disks: Vec<DiskInfo>,
    pub selected_disk: PathBuf,
    pub disk_dirs: Vec<DirUsage>,
    pub cache: HashMap<PathBuf, Vec<DirUsage>>,
    pub scanning: bool,
    pub sys: SystemOverview,
    pub initialized: bool,
}

impl Default for StoragePanelState {
    fn default() -> Self {
        Self {
            disks: Vec::new(),
            selected_disk: PathBuf::from("/"),
            disk_dirs: Vec::new(),
            cache: HashMap::new(),
            scanning: false,
            sys: SystemOverview::default(),
            initialized: false,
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

pub fn analyze_top_dirs(target: &StdPath) -> Vec<DirUsage> {
    let scan_path = if target == StdPath::new("/") {
        crate::home_dir()
    } else {
        target.to_path_buf()
    };

    let Ok(out) = Command::new("timeout")
        .args(["8", "du", "-B1", "-d", "1", "-x"])
        .arg(&scan_path)
        .output()
    else {
        return Vec::new();
    };
    let stdout = String::from_utf8_lossy(&out.stdout);
    let mut items: Vec<(u64, PathBuf)> = Vec::new();
    for line in stdout.lines() {
        let mut parts = line.splitn(2, '\t');
        let Some(sz_str) = parts.next() else { continue };
        let Some(p_str) = parts.next() else { continue };
        let p = PathBuf::from(p_str.trim());
        if p == scan_path {
            continue;
        }
        if let Ok(bytes) = sz_str.trim().parse::<u64>() {
            if bytes > 0 {
                items.push((bytes, p));
            }
        }
    }
    items.sort_by(|a, b| b.0.cmp(&a.0));
    items
        .into_iter()
        .take(8)
        .enumerate()
        .map(|(idx, (bytes, path))| {
            let name = path
                .file_name()
                .map(|n| n.to_string_lossy().to_string())
                .unwrap_or_else(|| path.to_string_lossy().to_string());
            DirUsage {
                name,
                path,
                bytes,
                color_idx: idx,
            }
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

impl StoragePanelState {
    pub fn open(&mut self, target_opt: Option<PathBuf>) -> Task<StorageMsg> {
        self.disks = list_disks();
        self.sys = load_system_overview();
        self.initialized = true;

        let target_mp = match target_opt {
            Some(ref p) => resolve_mount_point(&self.disks, p),
            None => self.selected_disk.clone(),
        };
        self.select_disk(target_mp, false)
    }

    pub fn select_disk(&mut self, mp: PathBuf, force_refresh: bool) -> Task<StorageMsg> {
        self.selected_disk = mp.clone();
        if !force_refresh {
            if let Some(cached) = self.cache.get(&mp) {
                self.disk_dirs = cached.clone();
                self.scanning = false;
                return Task::none();
            }
        }
        self.disk_dirs.clear();
        self.scanning = true;
        Task::perform(
            async move {
                let dirs = tokio::task::spawn_blocking({
                    let p = mp.clone();
                    move || analyze_top_dirs(&p)
                })
                .await
                .unwrap_or_default();
                (mp, dirs)
            },
            |(mp, dirs)| StorageMsg::DirsLoaded(mp, dirs),
        )
    }

    pub fn update(&mut self, msg: StorageMsg) -> (Task<StorageMsg>, Option<PathBuf>, bool) {
        match msg {
            StorageMsg::SelectDisk(mp) => (self.select_disk(mp, false), None, false),
            StorageMsg::Refresh => {
                self.disks = list_disks();
                self.sys = load_system_overview();
                self.cache.remove(&self.selected_disk);
                let mp = self.selected_disk.clone();
                (self.select_disk(mp, true), None, false)
            }
            StorageMsg::DirsLoaded(mp, dirs) => {
                self.cache.insert(mp.clone(), dirs.clone());
                if self.selected_disk == mp {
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
        let mem_ratio = if self.sys.mem_total > 0 {
            (self.sys.mem_used as f32 / self.sys.mem_total as f32).clamp(0.0, 1.0)
        } else {
            0.0
        };

        let top_header = Row::new()
            .spacing(10)
            .align_y(Alignment::Center)
            .push(icon::from_name("drive-harddisk-symbolic").size(22))
            .push(
                Column::new()
                    .spacing(1)
                    .width(Length::Fill)
                    .push(text::title3("存储与系统总览"))
                    .push(text::caption(format!(
                        "{} · 共挂载 {} 个存储卷",
                        self.sys.hostname,
                        self.disks.len()
                    ))),
            )
            .push(
                button::standard("刷新统计")
                    .leading_icon(icon::from_name("view-refresh-symbolic"))
                    .on_press(map_msg(StorageMsg::Refresh)),
            )
            .push(
                button::suggested("返回文件")
                    .leading_icon(icon::from_name("go-previous-symbolic"))
                    .on_press(map_msg(StorageMsg::BackToFiles)),
            );

        let kpi_sys = container(
            Column::new()
                .spacing(6)
                .push(
                    Row::new()
                        .spacing(6)
                        .align_y(Alignment::Center)
                        .push(icon::from_name("computer-symbolic").size(15))
                        .push(text::caption("系统与处理器")),
                )
                .push(text::title4(&self.sys.os_name))
                .push(text::caption(format!(
                    "{} · {} 线程",
                    self.sys.cpu_model, self.sys.cpu_cores
                ))),
        )
        .class(cosmic::theme::Container::Card)
        .padding(14)
        .width(Length::Fill)
        .height(Length::Fixed(104.0));

        let kpi_mem = container(
            Column::new()
                .spacing(6)
                .push(
                    Row::new()
                        .spacing(6)
                        .align_y(Alignment::Center)
                        .push(icon::from_name("preferences-system-symbolic").size(15))
                        .push(text::caption("内存占用").width(Length::Fill))
                        .push(text::caption(format!("{}%", (mem_ratio * 100.0).round() as u32))),
                )
                .push(text::title4(format!(
                    "{} / {}",
                    format_bytes_binary(self.sys.mem_used),
                    format_bytes_binary(self.sys.mem_total)
                )))
                .push(colored_bar_widget(mem_ratio, SLICE_COLORS[1], 6.0)),
        )
        .class(cosmic::theme::Container::Card)
        .padding(14)
        .width(Length::Fill)
        .height(Length::Fixed(104.0));

        let kpi_disk = container(
            Column::new()
                .spacing(6)
                .push(
                    Row::new()
                        .spacing(6)
                        .align_y(Alignment::Center)
                        .push(icon::from_name("drive-harddisk-symbolic").size(15))
                        .push(text::caption("全机磁盘总存储").width(Length::Fill))
                        .push(text::caption(format!("{}%", (all_ratio * 100.0).round() as u32))),
                )
                .push(text::title4(format!(
                    "可用 {} / {}",
                    format_bytes_binary(avail_all),
                    format_bytes_binary(total_all)
                )))
                .push(colored_bar_widget(all_ratio, SLICE_COLORS[0], 6.0)),
        )
        .class(cosmic::theme::Container::Card)
        .padding(14)
        .width(Length::Fill)
        .height(Length::Fixed(104.0));

        let kpi_row = Row::new()
            .spacing(12)
            .push(kpi_sys)
            .push(kpi_mem)
            .push(kpi_disk);

        let mut disk_tabs = Row::new().spacing(10).align_y(Alignment::Center);
        for d in &self.disks {
            let active = d.mount_point == self.selected_disk;
            let ratio = d.used_ratio();
            let pct = (ratio * 100.0).round() as u32;
            let bar_color = if pct >= 85 {
                SLICE_COLORS[2]
            } else if active {
                SLICE_COLORS[0]
            } else {
                SLICE_COLORS[1]
            };

            let card_inner = Column::new()
                .spacing(5)
                .width(Length::Fixed(190.0))
                .push(
                    Row::new()
                        .spacing(6)
                        .align_y(Alignment::Center)
                        .push(icon::from_name("drive-harddisk-symbolic").size(15))
                        .push(text::body(&d.label).width(Length::Fill))
                        .push(text::caption(format!("{}%", pct))),
                )
                .push(colored_bar_widget(ratio, bar_color, 4.0))
                .push(text::caption(format!(
                    "{} · 剩 {}",
                    d.fs_type,
                    format_bytes_binary(d.avail)
                )));

            let btn = button::custom(card_inner)
                .padding([10, 12])
                .class(if active {
                    cosmic::theme::Button::Standard
                } else {
                    cosmic::theme::Button::MenuItem
                })
                .on_press(map_msg(StorageMsg::SelectDisk(d.mount_point.clone())));
            disk_tabs = disk_tabs.push(btn);
        }

        let current_disk = self
            .disks
            .iter()
            .find(|d| d.mount_point == self.selected_disk)
            .or_else(|| self.disks.first());

        let detail_section: Element<'a, M> = if let Some(disk) = current_disk {
            let top_sum: u64 = self.disk_dirs.iter().take(6).map(|d| d.bytes).sum();
            let other_used = disk.used.saturating_sub(top_sum);

            let legend_row = |color: Color, name: &'static str, bytes: u64| {
                Row::new()
                    .spacing(8)
                    .align_y(Alignment::Center)
                    .push(color_dot_color(color))
                    .push(text::caption(name).width(Length::Fill))
                    .push(text::caption(format_bytes_binary(bytes)))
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
                            .push(text::title4(&disk.label).width(Length::Fill))
                            .push(text::caption(&disk.fs_type)),
                    )
                    .push(pie_chart_widget(disk, &self.disk_dirs))
                    .push(
                        Column::new()
                            .spacing(6)
                            .width(Length::Fill)
                            .push(legend_row(SLICE_COLORS[0], "大目录合计", top_sum))
                            .push(legend_row(OTHER_SLICE_COLOR, "系统 / 其他已用", other_used))
                            .push(legend_row(FREE_SLICE_COLOR, "可用剩余空间", disk.avail)),
                    )
                    .push(divider::horizontal::light())
                    .push(text::caption(format!(
                        "{}  →  {}",
                        disk.device,
                        disk.mount_point.display()
                    )))
                    .push(
                        button::suggested("打开该磁盘目录")
                            .on_press(map_msg(StorageMsg::OpenPath(disk.mount_point.clone())))
                            .width(Length::Fill),
                    ),
            )
            .class(cosmic::theme::Container::Card)
            .padding(18)
            .width(Length::Fixed(325.0))
            .height(Length::Fill);

            let mut dir_list = Column::new()
                .spacing(6)
                .push(
                    Row::new()
                        .align_y(Alignment::Center)
                        .push(
                            text::title4(if disk.mount_point == StdPath::new("/") {
                                "主目录空间占用排行"
                            } else {
                                "一级目录空间占用排行"
                            })
                            .width(Length::Fill),
                        )
                        .push(text::caption("点击直达目录清理")),
                )
                .push(divider::horizontal::light());

            if self.scanning {
                dir_list = dir_list.push(
                    container(text::caption("正在后台统计大目录空间占用，请稍候…")).padding(16),
                );
            } else if self.disk_dirs.is_empty() {
                dir_list = dir_list.push(
                    container(text::caption("暂无子目录占用数据")).padding(16),
                );
            } else {
                let max_bytes = self
                    .disk_dirs
                    .first()
                    .map(|d| d.bytes)
                    .unwrap_or(1)
                    .max(1) as f32;
                for d in &self.disk_dirs {
                    let pct = if disk.total > 0 {
                        (d.bytes as f64 / disk.total as f64) * 100.0
                    } else {
                        0.0
                    };
                    let bar_ratio = (d.bytes as f32 / max_bytes).clamp(0.02, 1.0);
                    let slice_color = SLICE_COLORS[d.color_idx % SLICE_COLORS.len()];
                    let row_btn = button::custom(
                        Column::new()
                            .spacing(6)
                            .push(
                                Row::new()
                                    .spacing(8)
                                    .align_y(Alignment::Center)
                                    .push(color_dot_widget(d.color_idx))
                                    .push(icon::from_name("folder-symbolic").size(15))
                                    .push(text::body(&d.name).width(Length::Fill))
                                    .push(text::body(format_bytes_binary(d.bytes)))
                                    .push(text::caption(format!("({:.1}%)", pct))),
                            )
                            .push(colored_bar_widget(bar_ratio, slice_color, 5.0)),
                    )
                    .width(Length::Fill)
                    .padding([9, 12])
                    .class(cosmic::theme::Button::MenuItem)
                    .on_press(map_msg(StorageMsg::OpenPath(d.path.clone())));
                    dir_list = dir_list.push(row_btn);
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
            container(text::caption("未检测到磁盘信息")).padding(24).into()
        };

        let root = Column::new()
            .spacing(12)
            .padding(16)
            .height(Length::Fill)
            .push(top_header)
            .push(kpi_row)
            .push(scrollable::horizontal(disk_tabs))
            .push(detail_section);

        container(root).width(Length::Fill).height(Length::Fill).into()
    }
}

pub const SLICE_COLORS: [Color; 8] = [
    Color::from_rgb(0.87, 0.73, 0.44), // Warm Gold
    Color::from_rgb(0.36, 0.76, 0.90), // Sky Cyan
    Color::from_rgb(0.92, 0.48, 0.45), // Coral Red
    Color::from_rgb(0.46, 0.80, 0.56), // Emerald Green
    Color::from_rgb(0.71, 0.56, 0.90), // Soft Violet
    Color::from_rgb(0.94, 0.66, 0.32), // Amber Orange
    Color::from_rgb(0.35, 0.78, 0.72), // Mint Teal
    Color::from_rgb(0.86, 0.55, 0.72), // Rose Pink
];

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
