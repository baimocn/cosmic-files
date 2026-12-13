# cosmic-files (Enhanced Edition)
File manager for the COSMIC desktop environment — **增强定制版**（基于上游 [pop-os/cosmic-files](https://github.com/pop-os/cosmic-files) 二次开发）。

## 相比官方原版的新增特性

在 100% 保留官方原版 Wayland 原生拖拽、框选多选、标准回收站、缩略图、GVFS 外设/手机热插拔与多标签能力的基础上，无侵入式集成了三大实用增强：

1. **存储与系统总览（`src/storage_panel.rs`）**
   - 左侧磁盘区新增「**存储总览**」入口，同时支持**右键左侧任意磁盘/分区 →「查看存储与扇形图」**直达该盘分析。
   - 采用真正镂空的 Canvas 环形扇形图、同色系圆角目录占用进度条、以及系统/内存/全机磁盘等高 KPI 仪表盘，点击目录可直接跳回文件视图清理。
2. **统一应用管理与卸载中心（`src/app_manager.rs`）**
   - 位于左侧栏快速访问最后一栏「**应用与卸载**」，双列卡片展示真实应用图标并按占用体积排序。
   - 统一扫描并支持安全卸载 **Pacman 桌面应用 / 系统包、Flatpak、AppImage、绿色版（`~/opt`）及自建工具（`~/.local/bin`）**。
3. **NTFS 脏盘自动只读挂载兜底（`src/mounter/gvfs.rs`）**
   - 当外置 NTFS 移动硬盘因 Windows 快速启动或未安全弹出带有脏标志（dirty bit）导致常规挂载失败时，自动通过 `udisksctl` 以安全的**只读模式（`ro`）**挂载打开，避免直接报错打不开。

---

## Build the project from source

```sh
# Clone the project using `git`
git clone https://github.com/pop-os/cosmic-files
# Change to the directory that was created by `git`
cd cosmic-files
# Build an optimized version using `cargo`, this may take a while
cargo build --release
# Run the optimized version using `cargo`
cargo run --release
```

## Community and Contributing

The COSMIC desktop environment is maintained by System76 for use in Pop!_OS. A list of all COSMIC projects can be found in the
[cosmic-epoch](https://github.com/pop-os/cosmic-epoch) project's README. If you would like to discuss COSMIC and Pop!_OS, please
consider joining the [Pop!_OS Chat](https://chat.pop-os.org/). More information and links can be found on the
[Pop!_OS Website](https://pop.system76.com).

## License

This project is licensed under [GPLv3](LICENSE)
