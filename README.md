# COSMIC Files 增强版（个人深度定制）

基于 [pop-os/cosmic-files](https://github.com/pop-os/cosmic-files) 深度定制的 Linux 桌面文件管理器（适配 Arch / CachyOS + COSMIC 桌面环境），在完整保留原生 Wayland 拖拽、缩略图、回收站、MTP 手机与外接设备挂载能力的基础上，新增**仪表盘数据风**的存储监控、智能清理、大文件雷达与多协议应用管理中心。

## 核心增强功能

### 1. 存储与系统仪表盘（左侧栏 → 存储总览）
- **系统 KPI 仪表盘**：实时展示系统/CPU 线程、内存占用、全机磁盘可用空间与各挂载分区卡片（高占用 ≥85% 自动红色预警）。
- **环形图 + 目录逐层下钻**：点击目录排行中的任意文件夹即可直接向内下钻，顶部提供可点击跳转的面包屑导航与「返回上级」，左侧环形图实时联动展示当前目录占比；每行支持一键跳回常规文件视图。
- **智能存储清理（绿 / 黄分级）**：
  - **绿灯安全清理**：`pacman` 旧包缓存（`paccache -rk2`）、`systemd` 旧日志、回收站、缩略图、浏览器缓存。
  - **黄灯开发与构建缓存**：自动识别 `uv`、`pip`、`go-build`、`npm`、`cargo` 缓存，以及 `~/projects/` 下的 `target`、`node_modules`、`.venv` 等可重建构建产物。
  - 涉及管理员权限的系统清理项会自动在 `cosmic-term` 中透明执行。
- **大文件雷达（红灯警示）**：
  - 按实际磁盘块占用（`min(st_size, st_blocks * 512)`，避免稀疏镜像虚报）排查 `> 150 MB` 超大文件。
  - 支持切换扫描范围（主目录 / 外接与数据盘）及按类型筛选（全部 / 视频 / 压缩包 / 镜像 / 模型 / 其他）。
  - 绝不自动硬删，仅提供「定位目录」与「安全移入回收站」。

### 2. 应用管理与卸载中心（左侧栏 → 应用与卸载）
- **全来源统一纳管**：覆盖桌面 `pacman` 应用、Flatpak、`AppImage`、绿色版（`~/.local/opt`、`~/opt`）、系统第三方应用（`/opt/*`）与 `~/.local/bin` 本地工具，带来源着色徽章与体积占比条。
- **通用协议自动更新检测与一键全更**：
  - 支持 `pacman` / `AUR (paru)`、`Flatpak`、Electron 通用更新协议（自动解析 ASAR 版本与 `app-update.yml` / `pending/*.deb`）、VS Code / Forks 更新 API、GitHub Releases（自动复用本机 `gh auth token` 防限流）。
  - 支持单应用更新与顶栏 **「一键全部更新」**。
- **安全卸载与残留清理**：核心系统组件受保护禁止误删；卸载时可展开选择是否同步将残留配置/缓存安全移入回收站。

### 3. 挂载与日常体验增强
- **脏 NTFS 自动只读兜底**：当 Windows 双系统 NTFS 分区存在脏位导致默认挂载失败时，自动通过 `udisksctl` 以只读模式兜底挂载。
- **清爽侧边栏**：隐藏闲置的「网络」入口（地址栏仍保留 `sftp://`、`smb://` 协议支持），将「回收站」「应用与卸载」「存储总览」紧凑分组。

## 快速构建与部署

```bash
# 1. 编译并安装文件管理器本体
cargo build --release
install -Dm755 target/release/cosmic-files ~/.local/bin/cosmic-files

# 2. 一键安装配套后端引擎（更新器 + 存储清理器）
./scripts/install-helpers.sh
```

> 配套后端引擎位于 [`scripts/`](./scripts/) 目录，与 Rust 前端通过轻量 TSV 协议完全解耦；后续增改清理规则或更新源无需重新编译 `cosmic-files`。

## 致谢与许可

本项目衍生自 System76 的 [pop-os/cosmic-files](https://github.com/pop-os/cosmic-files)，遵循原仓库开源许可证（GPL-3.0）。
