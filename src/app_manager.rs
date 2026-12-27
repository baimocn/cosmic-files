// Unified App Manager & Safe Uninstaller Center for COSMIC Files
// Rebuilt with desktop-entry-first accurate matching, zero pacman -Qo zip drift,
// ~/.local/opt + ~/opt + ~/Applications + Flatpak + Pacman coverage,
// protected system packages, residual config cleanup, and terminal fallback.

use crate::storage_panel::{
    accent_strip_widget, colored_bar_widget, colored_text, empty_state_view, format_bytes_binary,
    pill_badge, semantic_banner, stacked_bar_widget, tinted_card, ACCENT_AMBER, ACCENT_CYAN,
    ACCENT_GOLD, ACCENT_GREEN, ACCENT_VIOLET,
};
use cosmic::iced::{Alignment, Color, Length, Task};
use cosmic::widget::{
    button, checkbox, container, divider, icon, scrollable, text, text_input, Column, Row,
};
use cosmic::Element;
use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AppSource {
    DesktopPacman,
    Flatpak,
    AppImage,
    Portable,
    SystemOpt,
    PacmanPkg,
    LocalBin,
}

impl AppSource {
    pub fn badge(self) -> &'static str {
        match self {
            AppSource::DesktopPacman => "系统应用 (pacman)",
            AppSource::Flatpak => "Flatpak",
            AppSource::AppImage => "AppImage",
            AppSource::Portable => "绿色版",
            AppSource::SystemOpt => "系统第三方 (/opt)",
            AppSource::PacmanPkg => "系统包",
            AppSource::LocalBin => "本地工具",
        }
    }

    pub fn is_desktop_app(self) -> bool {
        matches!(
            self,
            AppSource::DesktopPacman
                | AppSource::Flatpak
                | AppSource::AppImage
                | AppSource::Portable
                | AppSource::SystemOpt
        )
    }

    pub fn accent_color(self) -> Color {
        match self {
            AppSource::DesktopPacman => ACCENT_CYAN,
            AppSource::Flatpak => ACCENT_GREEN,
            AppSource::AppImage | AppSource::Portable => ACCENT_VIOLET,
            AppSource::SystemOpt => ACCENT_AMBER,
            AppSource::PacmanPkg | AppSource::LocalBin => ACCENT_GOLD,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AppFilter {
    DesktopApps,
    Updatable,
    PortableAndAppImage,
    Flatpak,
    SystemPkgs,
    LocalTools,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AppSort {
    SizeDesc,
    NameAsc,
}

#[derive(Debug, Clone)]
pub struct InstalledApp {
    pub name: String,
    pub id: String,
    pub subtitle: String,
    pub source: AppSource,
    pub size_bytes: u64,
    pub icon: Option<String>,
    pub desktop_file: Option<PathBuf>,
    pub install_dir: Option<PathBuf>,
    pub residual_dirs: Vec<PathBuf>,
    pub protected: bool,
    pub update_hint: Option<String>,
    pub pending_deb: Option<PathBuf>,
    pub launch_bin: Option<String>,
}

#[derive(Debug, Clone)]
pub enum AppMgrMsg {
    Refresh,
    AppsLoaded(Vec<InstalledApp>),
    UpdatesLoaded(HashMap<String, String>, String),
    FilterChanged(AppFilter),
    SortChanged(AppSort),
    SearchChanged(String),
    ToggleSysUpdatesExpand,
    UpdateSysPkgsInTerminal,
    RequestUninstall(String),
    ToggleCleanResidual(bool),
    CancelUninstall,
    ConfirmUninstall(String),
    UninstallInTerminal(String),
    UpdateInTerminal(String),
    UpdateAllInTerminal,
    UninstallDone(String, Result<String, String>),
    DismissBanner,
    OpenLocation(PathBuf),
    BackToFiles,
}

pub struct AppManagerState {
    pub apps_list: Vec<InstalledApp>,
    pub loaded: bool,
    pub scanning: bool,
    pub checking_updates: bool,
    pub update_health: Option<String>,
    pub expand_sys_updates: bool,
    pub filter: AppFilter,
    pub sort: AppSort,
    pub search: String,
    pub confirm_id: Option<String>,
    pub clean_residual: bool,
    pub busy_id: Option<String>,
    pub status_banner: Option<(bool, String)>, // (is_error, message)
}

impl Default for AppManagerState {
    fn default() -> Self {
        Self {
            apps_list: Vec::new(),
            loaded: false,
            scanning: false,
            checking_updates: false,
            update_health: None,
            expand_sys_updates: false,
            filter: AppFilter::DesktopApps,
            sort: AppSort::SizeDesc,
            search: String::new(),
            confirm_id: None,
            clean_residual: false,
            busy_id: None,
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
        self.checking_updates = true;
        // Two-stage async loading:
        // Stage 1 (<250ms): scan local installed apps + apply cached SWR update hints immediately
        // Stage 2 (background): run universal update checker & merge fresh hints without blocking UI
        let local_task = Task::perform(
            async move {
                tokio::task::spawn_blocking(scan_local_apps_with_cached_updates)
                    .await
                    .unwrap_or_default()
            },
            AppMgrMsg::AppsLoaded,
        );
        let update_task = Task::perform(
            async move {
                tokio::task::spawn_blocking(query_universal_updates)
                    .await
                    .unwrap_or_default()
            },
            |(map, health)| AppMgrMsg::UpdatesLoaded(map, health),
        );
        Task::batch([local_task, update_task])
    }

    /// Returns `(task, open_path_opt, back_to_files)`.
    pub fn update(&mut self, msg: AppMgrMsg) -> (Task<AppMgrMsg>, Option<PathBuf>, bool) {
        match msg {
            AppMgrMsg::Refresh => (self.refresh(), None, false),
            AppMgrMsg::AppsLoaded(list) => {
                self.apps_list = list;
                self.loaded = true;
                self.scanning = false;
                (Task::none(), None, false)
            }
            AppMgrMsg::UpdatesLoaded(updates, health) => {
                self.checking_updates = false;
                self.update_health = if health.is_empty() { None } else { Some(health.clone()) };
                crate::fast_scanner::save_updater_cache(&updates, &health);
                for app in &mut self.apps_list {
                    app.update_hint = updates.get(&app.id).cloned();
                }
                (Task::none(), None, false)
            }
            AppMgrMsg::ToggleSysUpdatesExpand => {
                self.expand_sys_updates = !self.expand_sys_updates;
                (Task::none(), None, false)
            }
            AppMgrMsg::UpdateSysPkgsInTerminal => {
                launch_terminal_sys_upgrade();
                self.status_banner = Some((
                    false,
                    "已在 COSMIC 终端启动系统底层与运行库更新（pacman -Syu），完成后点右上角刷新即可".to_string(),
                ));
                (Task::none(), None, false)
            }
            AppMgrMsg::FilterChanged(f) => {
                self.filter = f;
                self.confirm_id = None;
                (Task::none(), None, false)
            }
            AppMgrMsg::SortChanged(s) => {
                self.sort = s;
                (Task::none(), None, false)
            }
            AppMgrMsg::SearchChanged(q) => {
                self.search = q;
                (Task::none(), None, false)
            }
            AppMgrMsg::RequestUninstall(id) => {
                self.confirm_id = Some(id);
                self.clean_residual = false;
                (Task::none(), None, false)
            }
            AppMgrMsg::ToggleCleanResidual(v) => {
                self.clean_residual = v;
                (Task::none(), None, false)
            }
            AppMgrMsg::CancelUninstall => {
                self.confirm_id = None;
                self.clean_residual = false;
                (Task::none(), None, false)
            }
            AppMgrMsg::UninstallInTerminal(id) => {
                if let Some(app) = self.apps_list.iter().find(|a| a.id == id) {
                    launch_terminal_uninstall(app);
                    self.status_banner = Some((
                        false,
                        format!("已在 COSMIC 终端打开「{}」的交互式卸载，完成后点右上角刷新即可", app.name),
                    ));
                }
                self.confirm_id = None;
                (Task::none(), None, false)
            }
            AppMgrMsg::UpdateInTerminal(id) => {
                if let Some(app) = self.apps_list.iter().find(|a| a.id == id) {
                    launch_terminal_update(app);
                    self.status_banner = Some((
                        false,
                        format!("已在 COSMIC 终端打开「{}」的更新流程，完成后点右上角刷新即可", app.name),
                    ));
                }
                (Task::none(), None, false)
            }
            AppMgrMsg::UpdateAllInTerminal => {
                let count = self.apps_list.iter().filter(|a| a.update_hint.is_some()).count();
                launch_terminal_update_all();
                self.status_banner = Some((
                    false,
                    format!(
                        "已在 COSMIC 终端启动全部 {} 项应用的顺序更新，完成后点右上角刷新即可",
                        count
                    ),
                ));
                (Task::none(), None, false)
            }
            AppMgrMsg::ConfirmUninstall(id) => {
                self.confirm_id = None;
                let clean_res = self.clean_residual;
                self.clean_residual = false;
                if let Some(app) = self.apps_list.iter().find(|a| a.id == id).cloned() {
                    if app.protected {
                        self.status_banner = Some((
                            true,
                            format!("「{}」为核心系统组件，已受保护禁止一键卸载", app.name),
                        ));
                        return (Task::none(), None, false);
                    }
                    self.busy_id = Some(id.clone());
                    self.status_banner = Some((false, format!("正在卸载「{}」…", app.name)));
                    return (
                        Task::perform(
                            async move {
                                let res = tokio::task::spawn_blocking({
                                    let a = app.clone();
                                    move || uninstall_app(&a, clean_res)
                                })
                                .await
                                .unwrap_or_else(|e| Err(e.to_string()));
                                (id, res)
                            },
                            |(id, res)| AppMgrMsg::UninstallDone(id, res),
                        ),
                        None,
                        false,
                    );
                }
                (Task::none(), None, false)
            }
            AppMgrMsg::UninstallDone(id, res) => {
                self.busy_id = None;
                match res {
                    Ok(msg) => {
                        self.apps_list.retain(|a| a.id != id);
                        self.status_banner = Some((false, msg));
                    }
                    Err(err) => {
                        self.status_banner = Some((true, err));
                    }
                }
                (Task::none(), None, false)
            }
            AppMgrMsg::DismissBanner => {
                self.status_banner = None;
                (Task::none(), None, false)
            }
            AppMgrMsg::OpenLocation(p) => (Task::none(), Some(p), false),
            AppMgrMsg::BackToFiles => (Task::none(), None, true),
        }
    }

    fn resolve_icon_path(icon_spec: &str) -> Option<PathBuf> {
        let p = Path::new(icon_spec);
        if p.is_absolute() && p.exists() {
            return Some(p.to_path_buf());
        }
        let stem = icon_spec
            .strip_suffix(".png")
            .or_else(|| icon_spec.strip_suffix(".svg"))
            .unwrap_or(icon_spec);
        let home = crate::home_dir();
        let search_dirs = [
            home.join(".local/share/icons/hicolor/256x256/apps"),
            home.join(".local/share/icons/hicolor/128x128/apps"),
            home.join(".local/share/icons/hicolor/scalable/apps"),
            home.join(".local/share/icons"),
            PathBuf::from("/usr/share/pixmaps"),
        ];
        for dir in search_dirs {
            for ext in ["png", "svg", "xpm"] {
                let cand = dir.join(format!("{}.{}", stem, ext));
                if cand.exists() {
                    return Some(cand);
                }
            }
        }
        None
    }

    fn render_app_icon<'a, M: 'static>(icon_spec: Option<&str>, source: AppSource) -> Element<'a, M> {
        if let Some(ic) = icon_spec {
            if let Some(path) = Self::resolve_icon_path(ic) {
                return icon::icon(icon::from_path(path)).size(38).into();
            }
            let clean = ic
                .strip_suffix(".png")
                .or_else(|| ic.strip_suffix(".svg"))
                .unwrap_or(ic);
            if !clean.is_empty() && !clean.contains('/') {
                return icon::from_name(clean.to_string()).size(38).into();
            }
        }
        let fallback = match source {
            AppSource::DesktopPacman | AppSource::Flatpak | AppSource::SystemOpt => {
                "application-x-executable-symbolic"
            }
            AppSource::AppImage => "application-x-executable-symbolic",
            AppSource::Portable => "folder-symbolic",
            AppSource::PacmanPkg => "package-x-generic-symbolic",
            AppSource::LocalBin => "utilities-terminal-symbolic",
        };
        icon::from_name(fallback).size(34).into()
    }

    pub fn view<'a, M: Clone + 'static>(
        &'a self,
        map_msg: fn(AppMgrMsg) -> M,
    ) -> Element<'a, M> {
        let count_desktop = self
            .apps_list
            .iter()
            .filter(|a| a.source.is_desktop_app())
            .count();
        let count_updatable = self
            .apps_list
            .iter()
            .filter(|a| a.update_hint.is_some())
            .count();
        let count_portable = self
            .apps_list
            .iter()
            .filter(|a| {
                matches!(
                    a.source,
                    AppSource::AppImage | AppSource::Portable | AppSource::SystemOpt
                )
            })
            .count();
        let count_flatpak = self
            .apps_list
            .iter()
            .filter(|a| a.source == AppSource::Flatpak)
            .count();
        let count_sys = self
            .apps_list
            .iter()
            .filter(|a| a.source == AppSource::PacmanPkg)
            .count();
        let count_local = self
            .apps_list
            .iter()
            .filter(|a| a.source == AppSource::LocalBin)
            .count();

        let filter_btn = |label: String, f: AppFilter| {
            button::custom(text::caption(label))
                .padding([6, 12])
                .class(if self.filter == f {
                    cosmic::theme::Button::Suggested
                } else {
                    cosmic::theme::Button::Standard
                })
                .on_press(map_msg(AppMgrMsg::FilterChanged(f)))
        };

        let filter_tabs = Row::new()
            .spacing(6)
            .align_y(Alignment::Center)
            .push(filter_btn(
                format!("桌面应用 ({})", count_desktop),
                AppFilter::DesktopApps,
            ))
            .push(filter_btn(
                format!("可更新 ({})", count_updatable),
                AppFilter::Updatable,
            ))
            .push(filter_btn(
                format!("绿色版 / 第三方 ({})", count_portable),
                AppFilter::PortableAndAppImage,
            ))
            .push(filter_btn(
                format!("Flatpak ({})", count_flatpak),
                AppFilter::Flatpak,
            ))
            .push(filter_btn(
                format!("系统包 ({})", count_sys),
                AppFilter::SystemPkgs,
            ))
            .push(filter_btn(
                format!("本地工具 ({})", count_local),
                AppFilter::LocalTools,
            ));

        let next_sort = match self.sort {
            AppSort::SizeDesc => AppSort::NameAsc,
            AppSort::NameAsc => AppSort::SizeDesc,
        };
        let sort_label = match self.sort {
            AppSort::SizeDesc => "按体积 ↓",
            AppSort::NameAsc => "按名称 A-Z",
        };

        let toolbar_row = Row::new()
            .spacing(8)
            .align_y(Alignment::Center)
            .push(scrollable::horizontal(filter_tabs).width(Length::Fill))
            .push(
                button::standard(sort_label)
                    .padding([5, 10])
                    .on_press(map_msg(AppMgrMsg::SortChanged(next_sort))),
            )
            .push(
                text_input("搜索名称或包名...", &self.search)
                    .on_input(move |s| map_msg(AppMgrMsg::SearchChanged(s)))
                    .width(Length::Fixed(185.0)),
            )
            .push(
                button::icon(icon::from_name("view-refresh-symbolic"))
                    .on_press(map_msg(AppMgrMsg::Refresh)),
            );

        let q = self.search.trim().to_lowercase();
        let mut filtered: Vec<&InstalledApp> = self
            .apps_list
            .iter()
            .filter(|a| {
                let src_ok = match self.filter {
                    AppFilter::DesktopApps => a.source.is_desktop_app(),
                    AppFilter::Updatable => a.update_hint.is_some(),
                    AppFilter::PortableAndAppImage => matches!(
                        a.source,
                        AppSource::AppImage | AppSource::Portable | AppSource::SystemOpt
                    ),
                    AppFilter::Flatpak => a.source == AppSource::Flatpak,
                    AppFilter::SystemPkgs => a.source == AppSource::PacmanPkg,
                    AppFilter::LocalTools => a.source == AppSource::LocalBin,
                };
                let q_ok = q.is_empty()
                    || a.name.to_lowercase().contains(&q)
                    || a.id.to_lowercase().contains(&q)
                    || a.subtitle.to_lowercase().contains(&q);
                src_ok && q_ok
            })
            .collect();

        match self.sort {
            AppSort::SizeDesc => filtered.sort_by(|a, b| b.size_bytes.cmp(&a.size_bytes)),
            AppSort::NameAsc => {
                filtered.sort_by(|a, b| a.name.to_lowercase().cmp(&b.name.to_lowercase()))
            }
        }

        let total_shown_bytes: u64 = filtered.iter().map(|a| a.size_bytes).sum();
        let max_shown_bytes: f32 = filtered
            .iter()
            .map(|a| a.size_bytes)
            .max()
            .unwrap_or(1)
            .max(1) as f32;

        // Storage share breakdown for Dashboard stacked bar
        let bytes_pacman: u64 = filtered
            .iter()
            .filter(|a| matches!(a.source, AppSource::DesktopPacman | AppSource::PacmanPkg))
            .map(|a| a.size_bytes)
            .sum();
        let bytes_flatpak: u64 = filtered
            .iter()
            .filter(|a| a.source == AppSource::Flatpak)
            .map(|a| a.size_bytes)
            .sum();
        let bytes_portable: u64 = filtered
            .iter()
            .filter(|a| matches!(a.source, AppSource::AppImage | AppSource::Portable))
            .map(|a| a.size_bytes)
            .sum();
        let bytes_opt: u64 = filtered
            .iter()
            .filter(|a| matches!(a.source, AppSource::SystemOpt | AppSource::LocalBin))
            .map(|a| a.size_bytes)
            .sum();
        let denom = total_shown_bytes.max(1) as f32;

        let kpi_apps = tinted_card(
            Row::new()
                .spacing(10)
                .align_y(Alignment::Center)
                .push(accent_strip_widget(ACCENT_VIOLET, 44.0))
                .push(
                    Column::new()
                        .spacing(2)
                        .width(Length::Fill)
                        .push(text::caption("已装桌面应用"))
                        .push(
                            Row::new()
                                .spacing(8)
                                .align_y(Alignment::Center)
                                .push(colored_text(
                                    format!("{} 个", count_desktop),
                                    ACCENT_VIOLET,
                                    20.0,
                                ))
                                .push(text::caption(format!(
                                    "Flatpak {} · 第三方 {}",
                                    count_flatpak, count_portable
                                ))),
                        ),
                ),
            ACCENT_VIOLET,
            10.0,
        )
        .padding([10, 14])
        .width(Length::Fill);

        let count_updatable_desktop = self
            .apps_list
            .iter()
            .filter(|a| a.update_hint.is_some() && a.source.is_desktop_app())
            .count();
        let count_updatable_sys = self
            .apps_list
            .iter()
            .filter(|a| a.update_hint.is_some() && !a.source.is_desktop_app())
            .count();
        let upd_accent = if count_updatable > 0 {
            ACCENT_GREEN
        } else {
            ACCENT_CYAN
        };
        let kpi_updates = button::custom(
            tinted_card(
                Row::new()
                    .spacing(10)
                    .align_y(Alignment::Center)
                    .push(accent_strip_widget(upd_accent, 44.0))
                    .push(
                        Column::new()
                            .spacing(2)
                            .width(Length::Fill)
                            .push(
                                Row::new()
                                    .spacing(6)
                                    .align_y(Alignment::Center)
                                    .push(text::caption("可更新应用（点击筛选）").width(Length::Fill))
                                    .push(if self.checking_updates {
                                        pill_badge("联网检测中…".to_string(), ACCENT_CYAN)
                                    } else if self.update_health.is_some() {
                                        pill_badge("部分源超时".to_string(), ACCENT_AMBER)
                                    } else {
                                        pill_badge("✓ 已同步".to_string(), upd_accent)
                                    }),
                            )
                            .push(
                                Row::new()
                                    .spacing(8)
                                    .align_y(Alignment::Center)
                                    .push(colored_text(
                                        if count_updatable > 0 {
                                            format!("桌面 {} · 系统 {}", count_updatable_desktop, count_updatable_sys)
                                        } else {
                                            "全部最新".to_string()
                                        },
                                        upd_accent,
                                        18.0,
                                    )),
                            ),
                    ),
                upd_accent,
                10.0,
            )
            .padding([10, 14])
            .width(Length::Fill),
        )
        .padding(0)
        .class(cosmic::theme::Button::Text)
        .width(Length::Fill)
        .on_press(map_msg(AppMgrMsg::FilterChanged(AppFilter::Updatable)));

        let kpi_size = tinted_card(
            Row::new()
                .spacing(10)
                .align_y(Alignment::Center)
                .push(accent_strip_widget(ACCENT_GOLD, 44.0))
                .push(
                    Column::new()
                        .spacing(4)
                        .width(Length::Fill)
                        .push(
                            Row::new()
                                .spacing(6)
                                .align_y(Alignment::Center)
                                .push(text::caption("当前视图占用").width(Length::Fill))
                                .push(colored_text(
                                    format_bytes_binary(total_shown_bytes),
                                    ACCENT_GOLD,
                                    17.0,
                                )),
                        )
                        .push(stacked_bar_widget(
                            vec![
                                (ACCENT_CYAN, bytes_pacman as f32 / denom),
                                (ACCENT_GREEN, bytes_flatpak as f32 / denom),
                                (ACCENT_VIOLET, bytes_portable as f32 / denom),
                                (ACCENT_AMBER, bytes_opt as f32 / denom),
                            ],
                            7.0,
                        )),
                ),
            ACCENT_GOLD,
            10.0,
        )
        .padding([10, 14])
        .width(Length::Fill);

        let kpi_strip = Row::new()
            .spacing(12)
            .push(kpi_apps)
            .push(kpi_updates)
            .push(kpi_size);

        let mut grid = Column::new().spacing(10).padding([4, 2]);
        // In Updatable tab, fold non-desktop system library updates into one clean summary card
        // unless expanded, so desktop app updates are never buried by 100+ C/system libraries.
        let mut display_list: Vec<&InstalledApp> = Vec::with_capacity(filtered.len());
        if self.filter == AppFilter::Updatable && count_updatable_sys > 0 {
            let sys_upd_bytes: u64 = filtered
                .iter()
                .filter(|a| !a.source.is_desktop_app())
                .map(|a| a.size_bytes)
                .sum();
            let sys_summary = tinted_card(
                Row::new()
                    .spacing(12)
                    .align_y(Alignment::Center)
                    .push(accent_strip_widget(ACCENT_CYAN, 40.0))
                    .push(icon::from_name("package-x-generic-symbolic").size(24))
                    .push(
                        Column::new()
                            .spacing(2)
                            .width(Length::Fill)
                            .push(
                                Row::new()
                                    .spacing(8)
                                    .align_y(Alignment::Center)
                                    .push(text::title4(format!(
                                        "系统底层与运行库更新（{} 个包）",
                                        count_updatable_sys
                                    )))
                                    .push(pill_badge(
                                        format_bytes_binary(sys_upd_bytes),
                                        ACCENT_CYAN,
                                    )),
                            )
                            .push(text::caption(
                                "内核、驱动、系统运行库等底层包已自动归并，避免刷屏干扰桌面应用列表",
                            )),
                    )
                    .push(
                        button::standard(if self.expand_sys_updates {
                            "收起清单"
                        } else {
                            "展开清单"
                        })
                        .padding([5, 11])
                        .on_press(map_msg(AppMgrMsg::ToggleSysUpdatesExpand)),
                    )
                    .push(
                        button::suggested("一键系统升级")
                            .padding([5, 12])
                            .on_press(map_msg(AppMgrMsg::UpdateSysPkgsInTerminal)),
                    ),
                ACCENT_CYAN,
                10.0,
            )
            .padding([12, 14])
            .width(Length::Fill);
            grid = grid.push(sys_summary);

            for a in &filtered {
                if a.source.is_desktop_app() || self.expand_sys_updates {
                    display_list.push(*a);
                }
            }
        } else {
            display_list.extend(filtered.iter().copied());
        }

        if let Some(ref health_warn) = self.update_health {
            grid = grid.push(
                tinted_card(
                    Row::new()
                        .spacing(8)
                        .align_y(Alignment::Center)
                        .push(accent_strip_widget(ACCENT_AMBER, 16.0))
                        .push(text::caption(format!("⚠ 更新检测提示：{}", health_warn))),
                    ACCENT_AMBER,
                    8.0,
                )
                .padding([8, 12])
                .width(Length::Fill),
            );
        }

        for chunk in display_list.iter().take(160).collect::<Vec<_>>().chunks(2) {
            let mut r = Row::new().spacing(10);
            for app in chunk {
                let confirming = self.confirm_id.as_deref() == Some(app.id.as_str());
                let is_busy = self.busy_id.as_deref() == Some(app.id.as_str());
                let src_accent = app.source.accent_color();
                let size_ratio = (app.size_bytes as f32 / max_shown_bytes).clamp(0.03, 1.0);

                let mut right_actions = Row::new().spacing(6).align_y(Alignment::Center);
                if let Some(ref dir) = app.install_dir {
                    right_actions = right_actions.push(
                        button::icon(icon::from_name("folder-open-symbolic"))
                            .extra_small()
                            .on_press(map_msg(AppMgrMsg::OpenLocation(dir.clone()))),
                    );
                }

                if app.update_hint.is_some() && !confirming && !is_busy {
                    right_actions = right_actions.push(
                        button::suggested("更新")
                            .padding([5, 11])
                            .on_press(map_msg(AppMgrMsg::UpdateInTerminal(app.id.clone()))),
                    );
                }

                if app.protected {
                    right_actions = right_actions.push(pill_badge(
                        "系统保护".to_string(),
                        ACCENT_VIOLET,
                    ));
                } else if is_busy {
                    right_actions = right_actions.push(text::caption("卸载中…"));
                } else if !confirming {
                    right_actions = right_actions.push(
                        button::standard("卸载")
                            .padding([5, 11])
                            .on_press(map_msg(AppMgrMsg::RequestUninstall(app.id.clone()))),
                    );
                }

                let size_text = if app.size_bytes > 0 {
                    format_bytes_binary(app.size_bytes)
                } else {
                    "未知体积".to_string()
                };

                let mut meta_row = Row::new()
                    .spacing(6)
                    .align_y(Alignment::Center)
                    .push(pill_badge(app.source.badge().to_string(), src_accent))
                    .push(colored_text(size_text, src_accent, 13.0));
                if let Some(ref hint) = app.update_hint {
                    meta_row = meta_row.push(pill_badge(format!("⬆ {}", hint), ACCENT_GREEN));
                }

                let info_col = Column::new()
                    .spacing(4)
                    .width(Length::Fill)
                    .push(text::body(&app.name))
                    .push(meta_row)
                    .push(text::caption(&app.subtitle))
                    .push(colored_bar_widget(size_ratio, src_accent, 4.5));

                let top_row = Row::new()
                    .spacing(12)
                    .align_y(Alignment::Center)
                    .push(Self::render_app_icon(app.icon.as_deref(), app.source))
                    .push(info_col)
                    .push(right_actions);

                let mut card_col = Column::new().spacing(8).push(top_row);

                if confirming {
                    let action_desc = match app.source {
                        AppSource::DesktopPacman | AppSource::PacmanPkg => {
                            format!("将通过授权执行 pacman -Rns 卸载软件包「{}」", app.id)
                        }
                        AppSource::Flatpak => format!("将卸载 Flatpak 应用「{}」", app.id),
                        AppSource::SystemOpt => {
                            format!("位于系统目录 {}，需通过管理员权限移除（建议用「终端卸载」确认）", app.id)
                        }
                        AppSource::AppImage | AppSource::Portable | AppSource::LocalBin => {
                            "将把程序本体与快捷方式安全移入回收站（可还原）".to_string()
                        }
                    };
                    let mut confirm_box = Column::new()
                        .spacing(6)
                        .push(divider::horizontal::light())
                        .push(text::caption(action_desc));

                    if !app.residual_dirs.is_empty() {
                        let names: Vec<String> = app
                            .residual_dirs
                            .iter()
                            .filter_map(|p| p.file_name().map(|n| n.to_string_lossy().to_string()))
                            .collect();
                        confirm_box = confirm_box.push(
                            checkbox(self.clean_residual)
                                .label(format!(
                                    "同时将残留配置/缓存移入回收站（{}）",
                                    names.join("、")
                                ))
                                .on_toggle(move |v| map_msg(AppMgrMsg::ToggleCleanResidual(v))),
                        );
                    }

                    let mut btn_row = Row::new().spacing(8).align_y(Alignment::Center);
                    btn_row = btn_row.push(
                        button::destructive("确认卸载")
                            .padding([5, 12])
                            .on_press(map_msg(AppMgrMsg::ConfirmUninstall(app.id.clone()))),
                    );
                    if matches!(
                        app.source,
                        AppSource::DesktopPacman | AppSource::PacmanPkg | AppSource::SystemOpt
                    ) {
                        btn_row = btn_row.push(
                            button::standard("终端卸载")
                                .padding([5, 10])
                                .on_press(map_msg(AppMgrMsg::UninstallInTerminal(app.id.clone()))),
                        );
                    }
                    btn_row = btn_row.push(
                        button::standard("取消")
                            .padding([5, 10])
                            .on_press(map_msg(AppMgrMsg::CancelUninstall)),
                    );
                    confirm_box = confirm_box.push(btn_row);
                    card_col = card_col.push(confirm_box);
                }

                let card: Element<'a, M> = if app.update_hint.is_some() {
                    tinted_card(card_col, ACCENT_GREEN, 10.0)
                        .padding([12, 14])
                        .width(Length::Fill)
                        .into()
                } else {
                    container(card_col)
                        .class(cosmic::theme::Container::Card)
                        .padding([12, 14])
                        .width(Length::Fill)
                        .into()
                };

                r = r.push(card);
            }
            if chunk.len() == 1 {
                r = r.push(container(text::caption("")).width(Length::Fill));
            }
            grid = grid.push(r);
        }

        if self.scanning {
            grid = grid.push(empty_state_view(
                "system-search-symbolic",
                "正在扫描全机已装应用与可用更新",
                "正在并发检测 pacman / AUR / Flatpak / Electron / GitHub 协议…",
            ));
        } else if filtered.is_empty() {
            grid = grid.push(empty_state_view(
                if self.filter == AppFilter::Updatable {
                    "emblem-ok-symbolic"
                } else {
                    "system-software-install-symbolic"
                },
                if self.filter == AppFilter::Updatable {
                    "所有受支持协议的应用均已是最新版本"
                } else {
                    "当前分类下没有匹配的应用"
                },
                if self.filter == AppFilter::Updatable {
                    "可点击右上角刷新按钮重新联网检查更新"
                } else {
                    "尝试切换分类标签或清空搜索关键词"
                },
            ));
        }

        let mut header = Row::new()
            .spacing(10)
            .align_y(Alignment::Center)
            .push(icon::from_name("system-software-install-symbolic").size(22))
            .push(
                Column::new()
                    .spacing(1)
                    .width(Length::Fill)
                    .push(text::title3("应用管理与卸载中心"))
                    .push(text::caption(format!(
                        "当前分类 {} 项 · 合计占用 {}",
                        filtered.len(),
                        format_bytes_binary(total_shown_bytes)
                    ))),
            );
        if count_updatable > 0 {
            header = header.push(
                button::suggested(format!("一键全部更新 ({})", count_updatable))
                    .leading_icon(icon::from_name("software-update-available-symbolic"))
                    .on_press(map_msg(AppMgrMsg::UpdateAllInTerminal)),
            );
        }
        header = header.push(
            button::standard("返回文件")
                .leading_icon(icon::from_name("go-previous-symbolic"))
                .on_press(map_msg(AppMgrMsg::BackToFiles)),
        );

        let mut root = Column::new()
            .spacing(10)
            .padding(16)
            .height(Length::Fill)
            .push(header)
            .push(kpi_strip)
            .push(toolbar_row);

        if let Some((is_err, ref banner)) = self.status_banner {
            let prefix = if is_err { "⚠ " } else { "✓ " };
            root = root.push(semantic_banner(
                format!("{}{}", prefix, banner),
                map_msg(AppMgrMsg::DismissBanner),
            ));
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
    file_name: String,
    name: String,
    icon: Option<String>,
    exec: String,
    exec_bin: String,
    no_display: bool,
    hidden: bool,
}

fn extract_exec_bin(exec: &str) -> String {
    let mut tokens = exec.split_whitespace().peekable();
    while let Some(tok) = tokens.peek() {
        let clean = tok.trim_matches('"').trim_matches('\'');
        if clean == "env" || clean.contains('=') {
            tokens.next();
            continue;
        }
        return clean.to_string();
    }
    String::new()
}

fn parse_desktop_file(path: &Path) -> Option<DesktopMeta> {
    let content = fs::read_to_string(path).ok()?;
    let mut in_main = false;
    let mut name = String::new();
    let mut name_zh = String::new();
    let mut icon: Option<String> = None;
    let mut exec = String::new();
    let mut no_display = false;
    let mut hidden = false;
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
                "Hidden" => hidden = v.eq_ignore_ascii_case("true"),
                _ => {}
            }
        }
    }
    if !is_app || (name.is_empty() && name_zh.is_empty()) {
        return None;
    }
    let file_name = path
        .file_name()
        .map(|s| s.to_string_lossy().to_string())
        .unwrap_or_default();
    let exec_bin = extract_exec_bin(&exec);
    Some(DesktopMeta {
        path: path.to_path_buf(),
        file_name,
        name: if !name_zh.is_empty() { name_zh } else { name },
        icon,
        exec,
        exec_bin,
        no_display,
        hidden,
    })
}

/// Scan desktop entries respecting FreeDesktop override order (~/.local overrides /usr/share).
fn scan_effective_desktops() -> Vec<DesktopMeta> {
    let home = crate::home_dir();
    let dirs = [
        home.join(".local/share/applications"),
        PathBuf::from("/usr/share/applications"),
        PathBuf::from("/var/lib/flatpak/exports/share/applications"),
        home.join(".local/share/flatpak/exports/share/applications"),
    ];
    let mut seen_names = HashSet::new();
    let mut out = Vec::new();
    for dir in dirs {
        if let Ok(rd) = fs::read_dir(dir) {
            let mut files: Vec<PathBuf> = rd.flatten().map(|e| e.path()).collect();
            files.sort();
            for p in files {
                if p.extension().and_then(|s| s.to_str()) != Some("desktop") {
                    continue;
                }
                let fname = p
                    .file_name()
                    .map(|s| s.to_string_lossy().to_string())
                    .unwrap_or_default();
                if !seen_names.insert(fname) {
                    continue;
                }
                if let Some(meta) = parse_desktop_file(&p) {
                    if !meta.no_display
                        && !meta.hidden
                        && !meta.file_name.starts_with("wine-extension-")
                        && !meta.file_name.contains("-handler")
                        && !meta.file_name.contains("url-handler")
                    {
                        out.push(meta);
                    }
                }
            }
        }
    }
    out
}

fn parse_human_size(s: &str) -> u64 {
    let cleaned = s.replace('\u{a0}', " ");
    let parts: Vec<&str> = cleaned.split_whitespace().collect();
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

fn is_protected_pkg(pkg: &str) -> bool {
    matches!(
        pkg,
        "base"
            | "linux"
            | "linux-cachyos"
            | "glibc"
            | "systemd"
            | "pacman"
            | "bash"
            | "sudo"
            | "polkit"
            | "dbus"
            | "cosmic-session"
            | "cosmic-comp"
            | "cosmic-panel"
            | "cosmic-files"
            | "cosmic-settings"
            | "cosmic-greeter"
            | "cosmic-osd"
            | "cosmic-launcher"
            | "cosmic-app-library"
            | "cosmic-term"
            | "networkmanager"
            | "pipewire"
            | "wireplumber"
            | "fcitx5"
    )
}

fn detect_residual_dirs(app_name: &str, id_hint: &str) -> Vec<PathBuf> {
    let home = crate::home_dir();
    let candidates = [app_name, id_hint];
    let mut found = Vec::new();
    let mut seen = HashSet::new();
    for base in [home.join(".config"), home.join(".cache")] {
        let Ok(rd) = fs::read_dir(&base) else {
            continue;
        };
        for entry in rd.flatten() {
            let fname = entry.file_name().to_string_lossy().to_string();
            let lower = fname.to_lowercase();
            if lower.len() < 3 {
                continue;
            }
            for cand in candidates {
                let c = cand.to_lowercase();
                if c.len() >= 3 && (lower == c || lower == c.replace(' ', "-")) {
                    let p = entry.path();
                    if p.is_dir() && seen.insert(p.clone()) {
                        found.push(p);
                    }
                }
            }
        }
    }
    found
}

fn dir_du_map(dir: &Path) -> HashMap<PathBuf, u64> {
    crate::fast_scanner::fast_dir_size_map(dir)
}

fn find_matching_desktop<'a>(
    desktops: &'a [DesktopMeta],
    path: &Path,
    short_key: &str,
) -> Option<&'a DesktopMeta> {
    let path_str = path.to_string_lossy().to_lowercase();
    // 1. Exact path containment in Exec
    if let Some(m) = desktops
        .iter()
        .find(|d| d.exec.to_lowercase().contains(&path_str))
    {
        return Some(m);
    }
    // 2. Match stem/key in Exec or desktop filename (length >= 3 to avoid false positives)
    let key = short_key.to_lowercase();
    if key.len() >= 3 {
        let clean_key = key
            .split(['-', '_', '.'])
            .next()
            .unwrap_or(&key);
        if clean_key.len() >= 3 {
            if let Some(m) = desktops.iter().find(|d| {
                d.file_name.to_lowercase().starts_with(clean_key)
                    || d.exec_bin.to_lowercase().contains(clean_key)
            }) {
                return Some(m);
            }
        }
    }
    None
}

/// Accurate pacman owner query: parses `<path> is owned by <pkg>` directly (never uses zip!).
fn query_pacman_owners(paths: &[PathBuf]) -> HashMap<PathBuf, String> {
    let mut map = HashMap::new();
    if paths.is_empty() {
        return map;
    }
    let mut cmd = Command::new("pacman");
    cmd.env("LC_ALL", "C").arg("-Qo");
    for p in paths {
        cmd.arg(p);
    }
    if let Ok(out) = cmd.output() {
        let stdout = String::from_utf8_lossy(&out.stdout);
        for line in stdout.lines() {
            if let Some((path_part, rest)) = line.split_once(" is owned by ") {
                if let Some(pkg) = rest.split_whitespace().next() {
                    map.insert(PathBuf::from(path_part.trim()), pkg.to_string());
                }
            }
        }
    }
    map
}

/// Query pending pacman updates (`pacman -Qu`) without network blocking.
fn query_pacman_updates() -> HashMap<String, String> {
    let mut map = HashMap::new();
    if let Ok(out) = Command::new("pacman")
        .env("LC_ALL", "C")
        .args(["-Qu"])
        .output()
    {
        for line in String::from_utf8_lossy(&out.stdout).lines() {
            // Format: `pkg old -> new` or `pkg old -> new [ignored]`
            let ignored = line.contains("[ignored]");
            let clean = line.replace("[ignored]", "");
            let parts: Vec<&str> = clean.split_whitespace().collect();
            if parts.len() >= 4 && parts[2] == "->" {
                let pkg = parts[0].to_string();
                let new_ver = parts[3];
                let hint = if ignored {
                    format!("已被 IgnorePkg 锁定 → {}", new_ver)
                } else {
                    format!("可更新 → {}", new_ver)
                };
                map.insert(pkg, hint);
            }
        }
    }
    map
}

/// Query pending Flatpak app updates (bounded timeout so UI never hangs offline).
fn query_flatpak_updates() -> HashMap<String, String> {
    let mut map = HashMap::new();
    if let Ok(out) = Command::new("timeout")
        .env("LC_ALL", "C")
        .args([
            "4",
            "flatpak",
            "remote-ls",
            "--updates",
            "--app",
            "--columns=application,version",
        ])
        .output()
    {
        for line in String::from_utf8_lossy(&out.stdout).lines() {
            let parts: Vec<&str> = line.split('\t').collect();
            if !parts.is_empty() {
                let id = parts[0].trim();
                let ver = parts.get(1).map(|s| s.trim()).unwrap_or("");
                if !id.is_empty() {
                    let hint = if ver.is_empty() {
                        "有可用 Flatpak 更新".to_string()
                    } else {
                        format!("可更新 → {}", ver)
                    };
                    map.insert(id.to_string(), hint);
                }
            }
        }
    }
    map
}

fn scan_pacman_apps(desktops: &[DesktopMeta]) -> Vec<InstalledApp> {
    let updates = query_pacman_updates();
    // Collect candidate paths for ownership check: both /usr/share/applications/*.desktop and exec binaries under /usr or /opt
    let mut query_paths: Vec<PathBuf> = Vec::new();
    for d in desktops {
        if d.path.starts_with("/usr/share/applications") {
            query_paths.push(d.path.clone());
        } else if d.exec_bin.starts_with("/usr/") || d.exec_bin.starts_with("/opt/") {
            let p = PathBuf::from(&d.exec_bin);
            if p.exists() {
                query_paths.push(p);
            }
        }
    }
    let owner_map = query_pacman_owners(&query_paths);

    // Map pkg -> DesktopMeta accurately
    let mut pkg_to_desktop: HashMap<String, &DesktopMeta> = HashMap::new();
    for d in desktops {
        if let Some(pkg) = owner_map.get(&d.path) {
            pkg_to_desktop.entry(pkg.clone()).or_insert(d);
        } else if !d.exec_bin.is_empty() {
            if let Some(pkg) = owner_map.get(Path::new(&d.exec_bin)) {
                pkg_to_desktop.entry(pkg.clone()).or_insert(d);
            }
        }
    }

    // Query ALL installed packages (`-Qi`) so desktop apps installed as dependencies (or AUR) are also captured with exact size,
    // while keeping non-desktop system packages to explicitly installed (`-Qei`).
    let mut explicit_pkgs = HashSet::new();
    if let Ok(out) = Command::new("pacman").args(["-Qeq"]).output() {
        for line in String::from_utf8_lossy(&out.stdout).lines() {
            let s = line.trim();
            if !s.is_empty() {
                explicit_pkgs.insert(s.to_string());
            }
        }
    }

    let Ok(out) = Command::new("pacman")
        .env("LC_ALL", "C")
        .args(["-Qi"])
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

    let flush = |apps: &mut Vec<InstalledApp>, name: &mut String, desc: &mut String, size: &mut u64| {
        if !name.is_empty() {
            let update_hint = updates.get(name.as_str()).cloned();
            if let Some(meta) = pkg_to_desktop.get(name.as_str()) {
                let res_dirs = detect_residual_dirs(&meta.name, name);
                apps.push(InstalledApp {
                    name: meta.name.clone(),
                    id: name.clone(),
                    subtitle: format!("包名：{}", name),
                    source: AppSource::DesktopPacman,
                    size_bytes: *size,
                    icon: meta.icon.clone(),
                    desktop_file: Some(meta.path.clone()),
                    install_dir: None,
                    residual_dirs: res_dirs,
                    protected: is_protected_pkg(name),
                    update_hint,
                    pending_deb: None,
                    launch_bin: None,
                });
            } else if explicit_pkgs.contains(name.as_str()) {
                apps.push(InstalledApp {
                    name: name.clone(),
                    id: name.clone(),
                    subtitle: desc.chars().take(46).collect(),
                    source: AppSource::PacmanPkg,
                    size_bytes: *size,
                    icon: Some("package-x-generic-symbolic".to_string()),
                    desktop_file: None,
                    install_dir: None,
                    residual_dirs: Vec::new(),
                    protected: is_protected_pkg(name),
                    update_hint,
                    pending_deb: None,
                    launch_bin: None,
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
    let updates = query_flatpak_updates();
    let Ok(out) = Command::new("flatpak")
        .env("LC_ALL", "C")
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
            let matched = desktops.iter().find(|d| {
                d.file_name.to_lowercase().contains(&id.to_lowercase())
                    || d.exec.to_lowercase().contains(&id.to_lowercase())
            });
            apps.push(InstalledApp {
                name: matched.map(|m| m.name.clone()).unwrap_or(name),
                id: id.clone(),
                subtitle: id.clone(),
                source: AppSource::Flatpak,
                size_bytes: size,
                icon: matched
                    .and_then(|m| m.icon.clone())
                    .or_else(|| Some(id.clone())),
                desktop_file: matched.map(|m| m.path.clone()),
                install_dir: None,
                residual_dirs: Vec::new(),
                protected: false,
                update_hint: updates.get(&id).cloned(),
                pending_deb: None,
                launch_bin: None,
            });
        }
    }
    apps
}

/// Detect pending Electron `.deb` update cached by `electron-updater` via `resources/app-update.yml`.
fn detect_pending_deb_update(app_dir: &Path) -> Option<(PathBuf, String)> {
    let yml = fs::read_to_string(app_dir.join("resources/app-update.yml")).ok()?;
    let mut cache_dir_name = None;
    for line in yml.lines() {
        let trimmed = line.trim();
        if let Some(rest) = trimmed.strip_prefix("updaterCacheDirName:") {
            let val = rest.trim().trim_matches('\'').trim_matches('"').trim();
            if !val.is_empty() {
                cache_dir_name = Some(val.to_string());
                break;
            }
        }
    }
    let cache_name = cache_dir_name?;
    let pending_dir = crate::home_dir().join(".cache").join(cache_name).join("pending");
    let rd = fs::read_dir(&pending_dir).ok()?;
    for entry in rd.flatten() {
        let p = entry.path();
        if p.extension().and_then(|s| s.to_str()) == Some("deb") {
            let fname = p
                .file_name()
                .map(|n| n.to_string_lossy().to_string())
                .unwrap_or_else(|| "新版 .deb".to_string());
            let label = fname
                .trim_end_matches(".deb")
                .trim_end_matches("-amd64")
                .to_string();
            return Some((p, format!("待安装更新 → {}", label)));
        }
    }
    None
}

fn is_backup_dir_name(raw: &str) -> bool {
    let lower = raw.to_lowercase();
    lower.contains(".bak") || lower.ends_with(".old") || lower.ends_with("-bak")
}

/// Scan unmanaged third-party GUI apps under `/opt/*` (e.g., Antigravity, QQ, WeChat, Qoder).
fn scan_system_opt_apps(desktops: &[DesktopMeta]) -> Vec<InstalledApp> {
    let opt_dir = Path::new("/opt");
    let Ok(rd) = fs::read_dir(opt_dir) else {
        return Vec::new();
    };
    let mut cand_dirs: Vec<PathBuf> = Vec::new();
    for entry in rd.flatten() {
        let p = entry.path();
        if !p.is_dir() {
            continue;
        }
        let raw = entry.file_name().to_string_lossy().to_string();
        if raw.starts_with('.') || raw == "containerd" || is_backup_dir_name(&raw) {
            continue;
        }
        cand_dirs.push(p);
    }
    if cand_dirs.is_empty() {
        return Vec::new();
    }
    let owners = query_pacman_owners(&cand_dirs);
    let du = dir_du_map(opt_dir);
    let mut apps = Vec::new();

    for path in cand_dirs {
        // Skip directories already tracked by pacman (e.g. /opt/bytedance -> bytedance-feishu)
        if owners.contains_key(&path) {
            continue;
        }
        let raw = path
            .file_name()
            .map(|n| n.to_string_lossy().to_string())
            .unwrap_or_default();
        let Some(matched) = find_matching_desktop(desktops, &path, &raw) else {
            continue;
        };
        let size_bytes = du.get(&path).copied().unwrap_or(0);
        let res_dirs = detect_residual_dirs(&matched.name, &raw);
        apps.push(InstalledApp {
            name: matched.name.clone(),
            id: path.to_string_lossy().to_string(),
            subtitle: format!("/opt/{}", raw),
            source: AppSource::SystemOpt,
            size_bytes,
            icon: matched.icon.clone(),
            desktop_file: Some(matched.path.clone()),
            install_dir: Some(path),
            residual_dirs: res_dirs,
            protected: false,
            update_hint: None,
            pending_deb: None,
            launch_bin: Some(matched.exec_bin.clone()),
        });
    }
    apps
}

fn scan_portable_and_appimages(desktops: &[DesktopMeta]) -> Vec<InstalledApp> {
    let home = crate::home_dir();
    let mut apps = Vec::new();
    let mut seen_paths = HashSet::new();

    // 1. ~/Applications (both .AppImage files and app folders like v2rayN)
    let apps_dir = home.join("Applications");
    let apps_du = dir_du_map(&apps_dir);
    if let Ok(rd) = fs::read_dir(&apps_dir) {
        for entry in rd.flatten() {
            let path = entry.path();
            let raw = entry.file_name().to_string_lossy().to_string();
            if raw.starts_with('.') || raw == "squashfs-root" || is_backup_dir_name(&raw) {
                continue;
            }
            let is_appimage = raw.to_lowercase().ends_with(".appimage");
            if !is_appimage && !path.is_dir() {
                continue;
            }
            seen_paths.insert(path.clone());
            let size_bytes = apps_du
                .get(&path)
                .copied()
                .or_else(|| fs::metadata(&path).ok().map(|m| m.len()))
                .unwrap_or(0);
            let matched = find_matching_desktop(desktops, &path, &raw);
            let display = matched.map(|m| m.name.clone()).unwrap_or_else(|| {
                raw.trim_end_matches(".AppImage")
                    .trim_end_matches(".appimage")
                    .to_string()
            });
            let res_dirs = detect_residual_dirs(&display, &raw);
            apps.push(InstalledApp {
                name: display,
                id: path.to_string_lossy().to_string(),
                subtitle: format!("~/Applications/{}", raw),
                source: if is_appimage {
                    AppSource::AppImage
                } else {
                    AppSource::Portable
                },
                size_bytes,
                icon: matched.and_then(|m| m.icon.clone()),
                desktop_file: matched.map(|m| m.path.clone()),
                install_dir: Some(if path.is_dir() { path } else { apps_dir.clone() }),
                residual_dirs: res_dirs,
                protected: false,
                update_hint: None,
                pending_deb: None,
                launch_bin: None,
            });
        }
    }

    // 2. ~/.local/opt and ~/opt (standalone portable apps like Telegram, ChatGPT, VSCode, Blender, Zotero)
    for (dir, prefix) in [
        (home.join(".local/opt"), "~/.local/opt"),
        (home.join("opt"), "~/opt"),
    ] {
        let du = dir_du_map(&dir);
        if let Ok(rd) = fs::read_dir(&dir) {
            for entry in rd.flatten() {
                let path = entry.path();
                if !path.is_dir() {
                    continue;
                }
                let raw = entry.file_name().to_string_lossy().to_string();
                if raw.starts_with('.') || is_backup_dir_name(&raw) {
                    continue;
                }
                seen_paths.insert(path.clone());
                let size_bytes = du.get(&path).copied().unwrap_or(0);
                let matched = find_matching_desktop(desktops, &path, &raw);
                let display = matched.map(|m| m.name.clone()).unwrap_or_else(|| raw.clone());
                let res_dirs = detect_residual_dirs(&display, &raw);
                let (pending_deb, update_hint) = match detect_pending_deb_update(&path) {
                    Some((deb_p, hint)) => (Some(deb_p), Some(hint)),
                    None => (None, None),
                };
                apps.push(InstalledApp {
                    name: display,
                    id: path.to_string_lossy().to_string(),
                    subtitle: format!("{}/{}", prefix, raw),
                    source: AppSource::Portable,
                    size_bytes,
                    icon: matched.and_then(|m| m.icon.clone()),
                    desktop_file: matched.map(|m| m.path.clone()),
                    install_dir: Some(path),
                    residual_dirs: res_dirs,
                    protected: false,
                    update_hint,
                    pending_deb,
                    launch_bin: matched.map(|m| m.exec_bin.clone()),
                });
            }
        }
    }

    // 3. Any remaining user .desktop AppImage outside ~/Applications (e.g. ~/services/zcode-switch/*.AppImage)
    for d in desktops {
        if d.exec_bin.to_lowercase().ends_with(".appimage") {
            let p = PathBuf::from(&d.exec_bin);
            if p.exists() && seen_paths.insert(p.clone()) {
                let size_bytes = fs::metadata(&p).ok().map(|m| m.len()).unwrap_or(0);
                let res_dirs = detect_residual_dirs(&d.name, &d.file_name);
                apps.push(InstalledApp {
                    name: d.name.clone(),
                    id: p.to_string_lossy().to_string(),
                    subtitle: d.exec_bin.replace(&home.to_string_lossy().to_string(), "~"),
                    source: AppSource::AppImage,
                    size_bytes,
                    icon: d.icon.clone(),
                    desktop_file: Some(d.path.clone()),
                    install_dir: p.parent().map(|pp| pp.to_path_buf()),
                    residual_dirs: res_dirs,
                    protected: false,
                    update_hint: None,
                    pending_deb: None,
                    launch_bin: Some(d.exec_bin.clone()),
                });
            }
        }
    }

    apps
}

fn scan_local_bins(desktops: &[DesktopMeta]) -> Vec<InstalledApp> {
    let home = crate::home_dir();
    let dir = home.join(".local/bin");
    let Ok(rd) = fs::read_dir(&dir) else {
        return Vec::new();
    };
    let mut apps = Vec::new();
    for entry in rd.flatten() {
        let path = entry.path();
        let raw = entry.file_name().to_string_lossy().to_string();
        if raw.starts_with('.')
            || raw.ends_with(".py")
            || raw.ends_with(".json")
            || raw.ends_with(".sig")
        {
            continue;
        }
        // Skip symlinks pointing to ~/opt or ~/.local/opt (already listed under Portable)
        if let Ok(target) = fs::read_link(&path) {
            let ts = target.to_string_lossy();
            if ts.contains("/opt/") || ts.contains("/tools/") {
                continue;
            }
        }
        let Ok(meta) = fs::metadata(&path) else {
            continue;
        };
        if !meta.is_file() || meta.len() < 4096 {
            continue;
        }
        let matched = find_matching_desktop(desktops, &path, &raw);
        apps.push(InstalledApp {
            name: matched.map(|m| m.name.clone()).unwrap_or_else(|| raw.clone()),
            id: path.to_string_lossy().to_string(),
            subtitle: format!("~/.local/bin/{}", raw),
            source: AppSource::LocalBin,
            size_bytes: meta.len(),
            icon: matched.and_then(|m| m.icon.clone()),
            desktop_file: matched.map(|m| m.path.clone()),
            install_dir: Some(dir.clone()),
            residual_dirs: Vec::new(),
            protected: raw == "cosmic-files" || raw.starts_with("cosmic-ime"),
            update_hint: None,
            pending_deb: None,
            launch_bin: None,
        });
    }
    apps
}

/// Query all pending updates across universal protocols via `~/.local/bin/cosmic-app-updater check --tsv`.
/// Returns `(updates_map, health_warnings)`.
fn query_universal_updates() -> (HashMap<String, String>, String) {
    let mut map = HashMap::new();
    let mut health = String::new();
    let updater = crate::home_dir().join(".local/bin/cosmic-app-updater");
    if !updater.exists() {
        return (map, health);
    }
    if let Ok(out) = Command::new("timeout")
        .args(["14"])
        .arg(&updater)
        .args(["check", "--tsv"])
        .output()
    {
        for line in String::from_utf8_lossy(&out.stdout).lines() {
            let mut parts = line.splitn(3, '\t');
            if let (Some(id), Some(_proto), Some(hint)) = (parts.next(), parts.next(), parts.next()) {
                let id = id.trim();
                let hint = hint.trim();
                if id == "__HEALTH__" {
                    health = hint.to_string();
                } else if !id.is_empty() && !hint.is_empty() {
                    map.insert(id.to_string(), hint.to_string());
                }
            }
        }
    }
    (map, health)
}

/// Fast Stage-1 local scan (<250ms): scans installed apps + applies cached SWR update hints.
pub fn scan_local_apps_with_cached_updates() -> Vec<InstalledApp> {
    let desktops = scan_effective_desktops();
    let cached_updates = crate::fast_scanner::load_updater_cache()
        .map(|(_, _, map)| map)
        .unwrap_or_default();
    let mut all = Vec::new();
    let mut seen_ids = HashSet::new();

    for mut app in scan_flatpak(&desktops)
        .into_iter()
        .chain(scan_portable_and_appimages(&desktops))
        .chain(scan_system_opt_apps(&desktops))
        .chain(scan_pacman_apps(&desktops))
        .chain(scan_local_bins(&desktops))
    {
        if let Some(hint) = cached_updates.get(&app.id) {
            app.update_hint = Some(hint.clone());
        }
        if seen_ids.insert(app.id.clone()) {
            all.push(app);
        }
    }

    all.sort_by(|a, b| b.size_bytes.cmp(&a.size_bytes));
    all
}

fn trash_path(p: &Path) -> Result<(), String> {
    if !p.exists() {
        return Ok(());
    }
    let out = Command::new("gio")
        .arg("trash")
        .arg(p)
        .output()
        .map_err(|e| format!("无法调用 gio trash: {}", e))?;
    if out.status.success() {
        Ok(())
    } else {
        let err = String::from_utf8_lossy(&out.stderr);
        if err.contains("Not supported") || err.contains("不支持") {
            Err("当前所在分区（如系统临时挂载或只读分区）不支持回收站，请在终端手动删除".to_string())
        } else {
            Err(format!("移入回收站失败：{}", err.trim()))
        }
    }
}

fn launch_terminal_update(app: &InstalledApp) {
    let safe_name = app.name.replace('\'', "");
    let safe_id = app.id.replace('\'', "");
    let script = format!(
        "echo '=== 通用协议自动更新：{} ==='; \
         ~/.local/bin/cosmic-app-updater upgrade '{}'; \
         echo ''; echo '执行结束，按回车关闭窗口...'; read -r",
        safe_name, safe_id
    );
    let _ = Command::new("cosmic-term")
        .args(["-e", "bash", "-lc", &script])
        .spawn();
}

fn launch_terminal_update_all() {
    let script = "echo '=== COSMIC 应用中心 · 一键全部更新 ==='; \
         ~/.local/bin/cosmic-app-updater upgrade all; \
         echo ''; echo '全部更新流程结束，按回车关闭窗口后在界面点刷新即可...'; read -r";
    let _ = Command::new("cosmic-term")
        .args(["-e", "bash", "-lc", script])
        .spawn();
}

fn launch_terminal_sys_upgrade() {
    let script = "echo '=== COSMIC 应用中心 · 系统底层与运行库更新 ==='; \
         if command -v paru >/dev/null 2>&1; then paru -Syu; else sudo pacman -Syu; fi; \
         echo ''; echo '系统更新结束，按回车关闭窗口后在界面点刷新即可...'; read -r";
    let _ = Command::new("cosmic-term")
        .args(["-e", "bash", "-lc", script])
        .spawn();
}

fn launch_terminal_uninstall(app: &InstalledApp) {
    let safe_name = app.name.replace('\'', "");
    let safe_id = app.id.replace('\'', "");
    let script = match app.source {
        AppSource::SystemOpt => format!(
            "echo '=== 交互式卸载 /opt 第三方应用：{} ({}) ==='; \
             echo '即将删除目录：{}'; \
             read -p '确认删除请输入 yes: ' ans; \
             if [ \"$ans\" = \"yes\" ]; then sudo rm -rf '{}'; echo '已删除'; else echo '已取消'; fi; \
             echo ''; echo '按回车关闭窗口...'; read -r",
            safe_name, safe_id, safe_id, safe_id
        ),
        _ => format!(
            "echo '=== 交互式卸载：{} ({}) ==='; \
             sudo pacman -Rns {}; \
             echo ''; echo '执行结束，按回车关闭窗口...'; read -r",
            safe_name, safe_id, safe_id
        ),
    };
    let _ = Command::new("cosmic-term")
        .args(["-e", "bash", "-lc", &script])
        .spawn();
}

pub fn uninstall_app(app: &InstalledApp, clean_residual: bool) -> Result<String, String> {
    if app.protected {
        return Err(format!("「{}」受系统保护，禁止卸载", app.name));
    }
    let home = crate::home_dir();
    let mut cleaned_extra = 0usize;

    let main_msg = match app.source {
        AppSource::DesktopPacman | AppSource::PacmanPkg => {
            let out = Command::new("pkexec")
                .env("LC_ALL", "C")
                .args(["pacman", "-Rns", "--noconfirm", &app.id])
                .output()
                .map_err(|e| format!("无法调用 pkexec 授权：{}", e))?;
            if out.status.success() {
                format!("已彻底卸载系统软件包「{}」({})", app.name, app.id)
            } else {
                let stderr = String::from_utf8_lossy(&out.stderr);
                let stdout = String::from_utf8_lossy(&out.stdout);
                let detail = if !stderr.trim().is_empty() {
                    stderr.trim()
                } else {
                    stdout.trim()
                };
                if detail.contains("dismissed") || detail.contains("Not authorized") {
                    return Err("已取消管理员授权（若无图形弹窗，请点「终端卸载」）".to_string());
                }
                let short: String = detail.lines().take(3).collect::<Vec<_>>().join(" | ");
                return Err(format!(
                    "卸载「{}」失败：{}（可点「终端卸载」手动处理依赖）",
                    app.name,
                    if short.is_empty() {
                        "被其他软件包依赖或权限不足"
                    } else {
                        &short
                    }
                ));
            }
        }
        AppSource::SystemOpt => {
            let p = PathBuf::from(&app.id);
            if !p.starts_with("/opt/") || p == Path::new("/opt/") {
                return Err("非法系统路径，已拒绝删除".to_string());
            }
            let out = Command::new("pkexec")
                .args(["rm", "-rf", &app.id])
                .output()
                .map_err(|e| format!("无法调用 pkexec 授权：{}", e))?;
            if out.status.success() {
                if let Some(ref desktop) = app.desktop_file {
                    if desktop.starts_with(&home) && desktop.exists() {
                        let _ = trash_path(desktop);
                    }
                }
                let _ = Command::new("update-desktop-database")
                    .arg(home.join(".local/share/applications"))
                    .output();
                format!("已移除系统第三方应用「{}」({})", app.name, app.id)
            } else {
                return Err("授权取消或无权限删除 /opt 目录，请改用「终端卸载」".to_string());
            }
        }
        AppSource::Flatpak => {
            let out = Command::new("flatpak")
                .args(["uninstall", "-y", &app.id])
                .output()
                .map_err(|e| format!("Flatpak 卸载失败：{}", e))?;
            if out.status.success() {
                format!("已卸载 Flatpak 应用「{}」", app.name)
            } else {
                let err = String::from_utf8_lossy(&out.stderr);
                return Err(format!("Flatpak 卸载失败：{}", err.trim()));
            }
        }
        AppSource::AppImage | AppSource::Portable | AppSource::LocalBin => {
            let p = PathBuf::from(&app.id);
            trash_path(&p)?;
            if let Some(ref desktop) = app.desktop_file {
                if desktop.starts_with(&home) && desktop.exists() {
                    let _ = trash_path(desktop);
                }
            }
            let _ = Command::new("update-desktop-database")
                .arg(home.join(".local/share/applications"))
                .output();
            format!("已移除「{}」（程序与快捷方式已安全放入回收站）", app.name)
        }
    };

    if clean_residual {
        for rdir in &app.residual_dirs {
            if rdir.starts_with(&home) && rdir.exists() && trash_path(rdir).is_ok() {
                cleaned_extra += 1;
            }
        }
    }

    if cleaned_extra > 0 {
        Ok(format!(
            "{}，并已将 {} 个残留配置目录移入回收站",
            main_msg, cleaned_extra
        ))
    } else {
        Ok(main_msg)
    }
}
