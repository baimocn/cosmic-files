// Unified App Manager & Safe Uninstaller Center for COSMIC Files

use crate::storage_panel::format_bytes_binary;
use cosmic::iced::{Alignment, Length, Task};
use cosmic::widget::{button, container, divider, icon, scrollable, text, text_input, Column, Row};
use cosmic::Element;
use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AppSource {
    DesktopPacman,
    Pacman,
    Flatpak,
    AppImage,
    OptPortable,
    LocalBin,
}

impl AppSource {
    pub fn badge(self) -> &'static str {
        match self {
            AppSource::DesktopPacman => "桌面应用 (pacman)",
            AppSource::Pacman => "系统包 (pacman)",
            AppSource::Flatpak => "Flatpak",
            AppSource::AppImage => "AppImage",
            AppSource::OptPortable => "绿色版 (opt)",
            AppSource::LocalBin => "自建工具",
        }
    }

    pub fn is_gui_app(self) -> bool {
        !matches!(self, AppSource::Pacman)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AppFilter {
    GuiApps,
    All,
    Pacman,
    Flatpak,
    AppImage,
    OptPortable,
    LocalBin,
}

#[derive(Debug, Clone)]
pub struct InstalledApp {
    pub name: String,
    pub id: String,
    pub source: AppSource,
    pub size_bytes: u64,
    pub icon: Option<String>,
    pub desktop_file: Option<PathBuf>,
}

#[derive(Debug, Clone)]
pub enum AppMgrMsg {
    Refresh,
    AppsLoaded(Vec<InstalledApp>),
    FilterChanged(AppFilter),
    SearchChanged(String),
    RequestUninstall(String),
    CancelUninstall,
    ConfirmUninstall(String),
    UninstallDone(String, Result<String, String>),
    BackToFiles,
}

pub struct AppManagerState {
    pub apps_list: Vec<InstalledApp>,
    pub loaded: bool,
    pub scanning: bool,
    pub filter: AppFilter,
    pub search: String,
    pub confirm_id: Option<String>,
    pub status_banner: Option<String>,
}

impl Default for AppManagerState {
    fn default() -> Self {
        Self {
            apps_list: Vec::new(),
            loaded: false,
            scanning: false,
            filter: AppFilter::GuiApps,
            search: String::new(),
            confirm_id: None,
            status_banner: None,
        }
    }
}

impl AppManagerState {
    pub fn ensure_loaded(&mut self) -> Task<AppMgrMsg> {
        if self.loaded || self.scanning {
            return Task::none();
        }
        self.refresh()
    }

    pub fn refresh(&mut self) -> Task<AppMgrMsg> {
        self.scanning = true;
        Task::perform(
            async move {
                tokio::task::spawn_blocking(scan_all_apps)
                    .await
                    .unwrap_or_default()
            },
            AppMgrMsg::AppsLoaded,
        )
    }

    pub fn update(&mut self, msg: AppMgrMsg) -> (Task<AppMgrMsg>, bool) {
        match msg {
            AppMgrMsg::Refresh => (self.refresh(), false),
            AppMgrMsg::AppsLoaded(list) => {
                self.apps_list = list;
                self.loaded = true;
                self.scanning = false;
                (Task::none(), false)
            }
            AppMgrMsg::FilterChanged(f) => {
                self.filter = f;
                (Task::none(), false)
            }
            AppMgrMsg::SearchChanged(q) => {
                self.search = q;
                (Task::none(), false)
            }
            AppMgrMsg::RequestUninstall(id) => {
                self.confirm_id = Some(id);
                (Task::none(), false)
            }
            AppMgrMsg::CancelUninstall => {
                self.confirm_id = None;
                (Task::none(), false)
            }
            AppMgrMsg::ConfirmUninstall(id) => {
                self.confirm_id = None;
                if let Some(app) = self.apps_list.iter().find(|a| a.id == id).cloned() {
                    self.status_banner = Some(format!("正在卸载 {} …", app.name));
                    return (
                        Task::perform(
                            async move {
                                let res = tokio::task::spawn_blocking({
                                    let a = app.clone();
                                    move || uninstall_app(&a)
                                })
                                .await
                                .unwrap_or_else(|e| Err(e.to_string()));
                                (id, res)
                            },
                            |(id, res)| AppMgrMsg::UninstallDone(id, res),
                        ),
                        false,
                    );
                }
                (Task::none(), false)
            }
            AppMgrMsg::UninstallDone(id, res) => {
                match res {
                    Ok(msg) => {
                        self.apps_list.retain(|a| a.id != id);
                        self.status_banner = Some(msg);
                    }
                    Err(err) => {
                        self.status_banner = Some(err);
                    }
                }
                (Task::none(), false)
            }
            AppMgrMsg::BackToFiles => (Task::none(), true),
        }
    }

    fn render_app_icon<'a, M: 'static>(icon_spec: Option<&str>) -> Element<'a, M> {
        if let Some(ic) = icon_spec {
            let p = Path::new(ic);
            if p.is_absolute() && p.exists() {
                return icon::icon(icon::from_path(p.to_path_buf())).size(36).into();
            }
            return icon::from_name(ic.to_string()).size(36).into();
        }
        icon::from_name("applications-other-symbolic").size(32).into()
    }

    pub fn view<'a, M: Clone + 'static>(
        &'a self,
        map_msg: fn(AppMgrMsg) -> M,
    ) -> Element<'a, M> {
        let filter_btn = |label: &'static str, f: AppFilter| {
            button::custom(text::caption(label))
                .padding([6, 12])
                .class(if self.filter == f {
                    cosmic::theme::Button::Suggested
                } else {
                    cosmic::theme::Button::Standard
                })
                .on_press(map_msg(AppMgrMsg::FilterChanged(f)))
        };

        let filter_row = Row::new()
            .spacing(6)
            .align_y(Alignment::Center)
            .push(filter_btn("桌面应用", AppFilter::GuiApps))
            .push(filter_btn("Flatpak", AppFilter::Flatpak))
            .push(filter_btn("AppImage", AppFilter::AppImage))
            .push(filter_btn("绿色版", AppFilter::OptPortable))
            .push(filter_btn("自建工具", AppFilter::LocalBin))
            .push(filter_btn("系统包", AppFilter::Pacman))
            .push(filter_btn("全部", AppFilter::All))
            .push(container(text::caption("")).width(Length::Fill))
            .push(
                text_input("搜索应用...", &self.search)
                    .on_input(move |s| map_msg(AppMgrMsg::SearchChanged(s)))
                    .width(Length::Fixed(190.0)),
            )
            .push(
                button::icon(icon::from_name("view-refresh-symbolic"))
                    .on_press(map_msg(AppMgrMsg::Refresh)),
            );

        let q = self.search.trim().to_lowercase();
        let filtered: Vec<&InstalledApp> = self
            .apps_list
            .iter()
            .filter(|a| {
                let src_ok = match self.filter {
                    AppFilter::GuiApps => a.source.is_gui_app(),
                    AppFilter::All => true,
                    AppFilter::Pacman => {
                        matches!(a.source, AppSource::Pacman | AppSource::DesktopPacman)
                    }
                    AppFilter::Flatpak => a.source == AppSource::Flatpak,
                    AppFilter::AppImage => a.source == AppSource::AppImage,
                    AppFilter::OptPortable => a.source == AppSource::OptPortable,
                    AppFilter::LocalBin => a.source == AppSource::LocalBin,
                };
                let q_ok = q.is_empty()
                    || a.name.to_lowercase().contains(&q)
                    || a.id.to_lowercase().contains(&q);
                src_ok && q_ok
            })
            .collect();

        let mut grid = Column::new().spacing(10).padding([4, 2]);
        for chunk in filtered.iter().take(120).collect::<Vec<_>>().chunks(2) {
            let mut r = Row::new().spacing(10);
            for app in chunk {
                let confirming = self.confirm_id.as_deref() == Some(app.id.as_str());
                let action_widget: Element<'a, M> = if confirming {
                    Row::new()
                        .spacing(6)
                        .push(
                            button::destructive("确认")
                                .on_press(map_msg(AppMgrMsg::ConfirmUninstall(app.id.clone()))),
                        )
                        .push(
                            button::standard("取消")
                                .on_press(map_msg(AppMgrMsg::CancelUninstall)),
                        )
                        .into()
                } else {
                    button::standard("卸载")
                        .on_press(map_msg(AppMgrMsg::RequestUninstall(app.id.clone())))
                        .into()
                };

                let card = container(
                    Row::new()
                        .spacing(12)
                        .align_y(Alignment::Center)
                        .push(Self::render_app_icon(app.icon.as_deref()))
                        .push(
                            Column::new()
                                .spacing(3)
                                .width(Length::Fill)
                                .push(text::body(&app.name))
                                .push(text::caption(format!(
                                    "{} · {}",
                                    app.source.badge(),
                                    format_bytes_binary(app.size_bytes)
                                ))),
                        )
                        .push(action_widget),
                )
                .class(cosmic::theme::Container::Card)
                .padding([12, 14])
                .width(Length::Fill);

                r = r.push(card);
            }
            if chunk.len() == 1 {
                r = r.push(container(text::caption("")).width(Length::Fill));
            }
            grid = grid.push(r);
        }

        if self.scanning {
            grid = grid.push(container(text::caption("正在后台扫描全机应用，请稍候…")).padding(24));
        } else if filtered.is_empty() {
            grid = grid.push(container(text::caption("没有匹配的应用")).padding(24));
        }

        let header = Row::new()
            .spacing(10)
            .align_y(Alignment::Center)
            .push(icon::from_name("system-software-install-symbolic").size(22))
            .push(
                Column::new()
                    .spacing(1)
                    .width(Length::Fill)
                    .push(text::title3("应用管理与卸载中心"))
                    .push(text::caption(format!(
                        "共匹配 {} 项（按占用空间排序）",
                        filtered.len()
                    ))),
            )
            .push(
                button::suggested("返回文件")
                    .leading_icon(icon::from_name("go-previous-symbolic"))
                    .on_press(map_msg(AppMgrMsg::BackToFiles)),
            );

        let mut root = Column::new()
            .spacing(12)
            .padding(16)
            .height(Length::Fill)
            .push(header)
            .push(filter_row);

        if let Some(ref banner) = self.status_banner {
            root = root.push(
                container(text::caption(banner))
                    .class(cosmic::theme::Container::Card)
                    .padding([8, 12])
                    .width(Length::Fill),
            );
        }

        root = root
            .push(divider::horizontal::light())
            .push(scrollable(grid).height(Length::Fill).width(Length::Fill));

        container(root).width(Length::Fill).height(Length::Fill).into()
    }
}

#[derive(Debug, Clone)]
struct DesktopMeta {
    path: PathBuf,
    name: String,
    icon: Option<String>,
    exec: String,
    no_display: bool,
}

fn parse_desktop_file(path: &Path) -> Option<DesktopMeta> {
    let content = fs::read_to_string(path).ok()?;
    let mut in_main = false;
    let mut name = String::new();
    let mut name_zh = String::new();
    let mut icon: Option<String> = None;
    let mut exec = String::new();
    let mut no_display = false;
    let mut is_app = false;

    for line in content.lines() {
        let trimmed = line.trim();
        if trimmed.starts_with('[') {
            in_main = trimmed == "[Desktop Entry]";
            continue;
        }
        if !in_main || trimmed.starts_with('#') || trimmed.is_empty() {
            continue;
        }
        if let Some((k, v)) = trimmed.split_once('=') {
            let k = k.trim();
            let v = v.trim();
            match k {
                "Type" => is_app = v == "Application",
                "Name" => name = v.to_string(),
                "Name[zh_CN]" => name_zh = v.to_string(),
                "Icon" if !v.is_empty() => icon = Some(v.to_string()),
                "Exec" => exec = v.to_string(),
                "NoDisplay" => no_display = v.eq_ignore_ascii_case("true"),
                _ => {}
            }
        }
    }
    if !is_app || (name.is_empty() && name_zh.is_empty()) {
        return None;
    }
    Some(DesktopMeta {
        path: path.to_path_buf(),
        name: if !name_zh.is_empty() { name_zh } else { name },
        icon,
        exec,
        no_display,
    })
}

fn scan_desktop_dirs() -> Vec<DesktopMeta> {
    let home = crate::home_dir();
    let dirs = [
        home.join(".local/share/applications"),
        PathBuf::from("/usr/share/applications"),
        PathBuf::from("/var/lib/flatpak/exports/share/applications"),
        home.join(".local/share/flatpak/exports/share/applications"),
    ];
    let mut out = Vec::new();
    for dir in dirs {
        if let Ok(rd) = fs::read_dir(dir) {
            for e in rd.flatten() {
                let p = e.path();
                if p.extension().and_then(|s| s.to_str()) == Some("desktop") {
                    if let Some(meta) = parse_desktop_file(&p) {
                        out.push(meta);
                    }
                }
            }
        }
    }
    out
}

fn parse_human_size(s: &str) -> u64 {
    let parts: Vec<&str> = s.split_whitespace().collect();
    if parts.is_empty() {
        return 0;
    }
    let val = parts[0].replace(',', ".").parse::<f64>().unwrap_or(0.0);
    let unit = parts.get(1).copied().unwrap_or("B").to_uppercase();
    let mult: f64 = match unit.as_str() {
        "KIB" | "KB" | "K" => 1024.0,
        "MIB" | "MB" | "M" => 1024.0 * 1024.0,
        "GIB" | "GB" | "G" => 1024.0 * 1024.0 * 1024.0,
        _ => 1.0,
    };
    (val * mult) as u64
}

fn find_matching_desktop<'a>(desktops: &'a [DesktopMeta], needle: &str) -> Option<&'a DesktopMeta> {
    let lower = needle.to_lowercase();
    desktops.iter().find(|d| {
        d.exec.to_lowercase().contains(&lower)
            || d.path.to_string_lossy().to_lowercase().contains(&lower)
    })
}

fn scan_pacman_explicit(desktops: &[DesktopMeta]) -> Vec<InstalledApp> {
    let sys_desktops: Vec<&DesktopMeta> = desktops
        .iter()
        .filter(|d| !d.no_display && d.path.starts_with("/usr/share/applications"))
        .collect();

    let mut pkg_to_desktop: HashMap<String, &DesktopMeta> = HashMap::new();
    if !sys_desktops.is_empty() {
        let mut cmd = Command::new("pacman");
        cmd.env("LC_ALL", "C").arg("-Qo");
        for d in &sys_desktops {
            cmd.arg(&d.path);
        }
        if let Ok(out) = cmd.output() {
            let stdout = String::from_utf8_lossy(&out.stdout);
            for (line, meta) in stdout.lines().zip(sys_desktops.iter()) {
                if let Some((_, rest)) = line.split_once(" is owned by ") {
                    if let Some(pkg) = rest.split_whitespace().next() {
                        pkg_to_desktop.entry(pkg.to_string()).or_insert(*meta);
                    }
                }
            }
        }
    }

    let Ok(out) = Command::new("pacman")
        .env("LC_ALL", "C")
        .args(["-Qei"])
        .output()
    else {
        return Vec::new();
    };
    if !out.status.success() {
        return Vec::new();
    }
    let stdout = String::from_utf8_lossy(&out.stdout);
    let mut apps = Vec::new();
    let mut cur_name = String::new();
    let mut cur_desc = String::new();
    let mut cur_size = 0u64;

    let flush =
        |apps: &mut Vec<InstalledApp>, name: &mut String, desc: &mut String, size: &mut u64| {
            if !name.is_empty() {
                if let Some(meta) = pkg_to_desktop.get(name.as_str()) {
                    apps.push(InstalledApp {
                        name: meta.name.clone(),
                        id: name.clone(),
                        source: AppSource::DesktopPacman,
                        size_bytes: *size,
                        icon: meta.icon.clone(),
                        desktop_file: Some(meta.path.clone()),
                    });
                } else {
                    let display = if desc.is_empty() {
                        name.clone()
                    } else {
                        format!(
                            "{} · {}",
                            name,
                            desc.chars().take(32).collect::<String>()
                        )
                    };
                    apps.push(InstalledApp {
                        name: display,
                        id: name.clone(),
                        source: AppSource::Pacman,
                        size_bytes: *size,
                        icon: Some("package-x-generic-symbolic".to_string()),
                        desktop_file: None,
                    });
                }
                name.clear();
                desc.clear();
                *size = 0;
            }
        };

    for line in stdout.lines() {
        if line.trim().is_empty() {
            flush(&mut apps, &mut cur_name, &mut cur_desc, &mut cur_size);
        } else if let Some(v) = line.strip_prefix("Name") {
            if let Some((_, val)) = v.split_once(':') {
                cur_name = val.trim().to_string();
            }
        } else if let Some(v) = line.strip_prefix("Description") {
            if let Some((_, val)) = v.split_once(':') {
                cur_desc = val.trim().to_string();
            }
        } else if let Some(v) = line.strip_prefix("Installed Size") {
            if let Some((_, val)) = v.split_once(':') {
                cur_size = parse_human_size(val.trim());
            }
        }
    }
    flush(&mut apps, &mut cur_name, &mut cur_desc, &mut cur_size);
    apps
}

fn scan_flatpak(desktops: &[DesktopMeta]) -> Vec<InstalledApp> {
    let Ok(out) = Command::new("flatpak")
        .args(["list", "--app", "--columns=name,application,size"])
        .output()
    else {
        return Vec::new();
    };
    if !out.status.success() {
        return Vec::new();
    }
    let mut apps = Vec::new();
    for line in String::from_utf8_lossy(&out.stdout).lines() {
        let parts: Vec<&str> = line.split('\t').collect();
        if parts.len() >= 2 {
            let name = parts[0].trim().to_string();
            let id = parts[1].trim().to_string();
            let size = parts.get(2).map(|s| parse_human_size(s)).unwrap_or(0);
            let matched = find_matching_desktop(desktops, &id);
            apps.push(InstalledApp {
                name: matched.map(|m| m.name.clone()).unwrap_or(name),
                id: id.clone(),
                source: AppSource::Flatpak,
                size_bytes: size,
                icon: matched
                    .and_then(|m| m.icon.clone())
                    .or_else(|| Some(id.clone())),
                desktop_file: matched.map(|m| m.path.clone()),
            });
        }
    }
    apps
}

fn scan_dir_apps(
    dir: PathBuf,
    source: AppSource,
    only_ext: Option<&str>,
    desktops: &[DesktopMeta],
) -> Vec<InstalledApp> {
    let mut apps = Vec::new();
    let Ok(rd) = fs::read_dir(&dir) else {
        return apps;
    };
    let mut size_map: HashMap<PathBuf, u64> = HashMap::new();
    if let Ok(out) = Command::new("du").args(["-B1", "-d", "1"]).arg(&dir).output() {
        for line in String::from_utf8_lossy(&out.stdout).lines() {
            let mut p = line.splitn(2, '\t');
            if let (Some(sz), Some(path)) = (p.next(), p.next()) {
                if let Ok(b) = sz.trim().parse::<u64>() {
                    size_map.insert(PathBuf::from(path.trim()), b);
                }
            }
        }
    }

    for entry in rd.flatten() {
        let path = entry.path();
        let raw_name = entry.file_name().to_string_lossy().to_string();
        if raw_name.starts_with('.') || raw_name == "squashfs-root" {
            continue;
        }
        if let Some(ext) = only_ext {
            if !raw_name.ends_with(ext) {
                continue;
            }
        }
        let size_bytes = size_map
            .get(&path)
            .copied()
            .or_else(|| fs::metadata(&path).ok().map(|m| m.len()))
            .unwrap_or(0);
        let matched = find_matching_desktop(desktops, &path.to_string_lossy());
        let display_name = matched
            .map(|m| m.name.clone())
            .unwrap_or_else(|| raw_name.clone());
        let icon = matched.and_then(|m| m.icon.clone()).or_else(|| {
            Some(
                match source {
                    AppSource::AppImage => "application-x-executable-symbolic",
                    AppSource::OptPortable => "folder-symbolic",
                    _ => "utilities-terminal-symbolic",
                }
                .to_string(),
            )
        });
        apps.push(InstalledApp {
            name: display_name,
            id: path.to_string_lossy().to_string(),
            source,
            size_bytes,
            icon,
            desktop_file: matched.map(|m| m.path.clone()),
        });
    }
    apps
}

pub fn scan_all_apps() -> Vec<InstalledApp> {
    let desktops = scan_desktop_dirs();
    let home = crate::home_dir();
    let mut all = Vec::new();
    let mut seen_ids = HashSet::new();

    for app in scan_flatpak(&desktops)
        .into_iter()
        .chain(scan_dir_apps(
            home.join("Applications"),
            AppSource::AppImage,
            Some(".AppImage"),
            &desktops,
        ))
        .chain(scan_dir_apps(
            home.join("opt"),
            AppSource::OptPortable,
            None,
            &desktops,
        ))
        .chain(scan_dir_apps(
            home.join(".local/bin"),
            AppSource::LocalBin,
            None,
            &desktops,
        ))
        .chain(scan_pacman_explicit(&desktops))
    {
        if seen_ids.insert(app.id.clone()) {
            all.push(app);
        }
    }

    all.sort_by(|a, b| {
        b.source
            .is_gui_app()
            .cmp(&a.source.is_gui_app())
            .then_with(|| b.size_bytes.cmp(&a.size_bytes))
    });
    all
}

pub fn uninstall_app(app: &InstalledApp) -> Result<String, String> {
    match app.source {
        AppSource::DesktopPacman | AppSource::Pacman => {
            let status = Command::new("pkexec")
                .args(["pacman", "-Rns", "--noconfirm", &app.id])
                .status()
                .map_err(|e| format!("无法调用 pkexec: {}", e))?;
            if status.success() {
                Ok(format!("已彻底卸载系统软件包：{}", app.id))
            } else {
                Err("卸载已取消或失败（可能被其他软件依赖）".to_string())
            }
        }
        AppSource::Flatpak => {
            let status = Command::new("flatpak")
                .args(["uninstall", "-y", &app.id])
                .status()
                .map_err(|e| format!("Flatpak 卸载失败: {}", e))?;
            if status.success() {
                Ok(format!("已卸载 Flatpak 应用：{}", app.name))
            } else {
                Err("Flatpak 卸载失败".to_string())
            }
        }
        AppSource::AppImage | AppSource::OptPortable | AppSource::LocalBin => {
            let p = PathBuf::from(&app.id);
            if p.exists() {
                let status = Command::new("gio")
                    .arg("trash")
                    .arg(&p)
                    .status()
                    .map_err(|e| format!("移至回收站失败: {}", e))?;
                if !status.success() {
                    return Err("移至回收站失败".to_string());
                }
            }
            if let Some(ref desktop) = app.desktop_file {
                if desktop.starts_with(crate::home_dir()) {
                    let _ = Command::new("gio").arg("trash").arg(desktop).status();
                }
            }
            Ok(format!("已移除 {}（原文件已安全放入系统回收站）", app.name))
        }
    }
}
