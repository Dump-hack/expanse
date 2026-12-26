# Yonder 项目架构与技术栈

Yonder 是一个常驻系统托盘的桌面应用。**Tauri 2 搭建桌面窗口并连接前后端，Rust 管理计时、统计和系统功能，HTML、CSS 和 JavaScript 负责界面。** 关闭所有可见窗口后，Rust 进程仍在后台计时，到点可以再次弹出休息窗口。[程序入口](../app/src-tauri/src/main.rs) · [应用主模块](../app/src-tauri/src/lib.rs) · [Tauri 配置](../app/src-tauri/tauri.conf.json)

本文对应 Yonder **1.0.13**，核对基线为仓库提交 `0a16549`。这一版的倒计时和统计由每台电脑独立维护。双 Mac 发现、配对和同步属于开发评审稿中的需求，尚未接入应用。[LAN Sync PRD v1.2](Yonder_LAN_Sync_PRD_v1.2.md)

## 1. 运行架构

```mermaid
flowchart TD
    UI["系统 WebView：设置、托盘弹窗、休息覆盖层等"]
    ENTRY["原生托盘菜单、全局快捷键、命令行、深链接"]
    HOST["Rust / Tauri 应用主模块（lib.rs）"]
    CORE["计时与提醒状态机（engine.rs）"]
    OS["操作系统：输入空闲、显示器、通知、媒体"]
    FILES["本机文件：设置、统计、恢复快照"]
    UI -->|"invoke：查询、操作、保存设置"| HOST
    HOST -->|"命令返回值、state 等事件"| UI
    ENTRY --> HOST
    HOST -->|"每秒 tick 或用户操作"| CORE
    CORE -->|"效果清单 Effect、状态快照 Snapshot"| HOST
    HOST <-->|"采集状态、执行系统操作"| OS
    HOST <-->|"读取、保存"| FILES
```

`main.rs` 调用 `yonder_lib::run()` 启动应用。`lib.rs` 在 Tauri 中注册插件、加载设置和统计、恢复可用的倒计时快照、建立托盘，并启动后台计时线程。Tauri 配置的初始窗口列表为空，设置页、预告和休息窗口都由 Rust 按需创建。[启动与窗口管理](../app/src-tauri/src/lib.rs) · [窗口配置](../app/src-tauri/tauri.conf.json)

**计时由 Rust 驱动。** 后台线程 `spawn_ticker` 约每秒读取输入空闲时长与智能暂停状态，交给 `Core::tick`。`Core` 持有设置、统计和计时状态。它更新内存中的数据，并返回一组待执行的操作（`Effect`）。主模块释放核心状态的互斥锁后执行这些操作，例如显示预告、打开休息窗口或保存统计。随后它更新托盘，并向已打开的 WebView 广播状态快照（`Snapshot`）。[计时状态机](../app/src-tauri/src/engine.rs) · [线程、效果执行与广播](../app/src-tauri/src/lib.rs)

**托盘和正式预告卡片共用计时动作。** 托盘发送 `take_break`。当发起设备上的 `prebreak` 窗口可见时，Tauri 将它转为预告使用的 `start_now`，提前执行计划休息。其他情况下保留手动短休息。设置预览使用独立的 `prebreak-preview` 窗口，鼠标旁提示使用 `cursor`。两者都不会触发托盘切换。[窗口创建](../app/src-tauri/src/lib.rs#L427) · [操作入口](../app/src-tauri/src/lib.rs#L1694)

两个入口用 `extend_break_countdown` 累加剩余时间，用 `skip` 跳过本轮。正式卡片携带显示时的计时上下文，单机和离线接续由本机校验，共享时由主机确认并执行。引擎用 `HidePrebreak` 收起预告，保证加时后仍在预告范围内的卡片可以继续操作。[计时路由](../app/src-tauri/src/lan_app.rs#L2167) · [加时逻辑](../app/src-tauri/src/engine.rs#L728)

引擎返回 `Effect::StartBreak` 后，主模块为每块显示器打开加载 `break.html` 的窗口。该页通过 `get_state` 取初始快照，之后监听 `state` 更新倒计时。选择「仅通知」样式时，主模块改发系统通知。[休息页渲染](../app/src/js/break.js)

## 2. 桌面界面

Tauri 的 `frontendDist` 直接指向 `app/src/`。HTML 定义页面结构，CSS 负责布局、主题和动画，JavaScript 以浏览器原生 ES 模块组织，通过 DOM 更新页面。系统 WebView 直接加载这些资源，项目没有 React、Vue、TypeScript 或前端打包步骤。Node.js 和 npm 用于开发、测试及调用 Tauri CLI。[前端配置](../app/src-tauri/tauri.conf.json) · [npm 清单](../app/package.json)

| 界面或资源 | 实现方式 | 源码入口 |
| --- | --- | --- |
| 设置、首次引导、今日与历史统计 | 共用一个设置窗口，JavaScript 切换视图、绑定表单并调用 Rust。周汇总、连续天数和导出格式的计算独立于 DOM | [页面](../app/src/index.html) · [交互](../app/src/js/settings.js) · [统计计算](../app/src/js/stats-logic.js) |
| 托盘 | 图标和菜单由 Rust 创建，带倒计时圆环和快捷操作的弹窗是单独的 WebView | [原生托盘](../app/src-tauri/src/lib.rs) · [托盘弹窗](../app/src/popover.html) |
| 休息预告与提醒 | 预告卡片、跟随鼠标的倒计时、姿势或眨眼等提醒各有页面入口 | [预告卡片](../app/src/prebreak.html) · [鼠标倒计时](../app/src/cursor.html) · [提醒卡片](../app/src/reminders.html) |
| 休息画面与声音 | 覆盖层显示背景、倒计时和练习。内置音效用 Web Audio 合成。「仅通知」模式开启声音时，由隐藏页面播放 | [休息页](../app/src/break.html) · [练习](../app/src/js/exercises.js) · [音效](../app/src/js/sounds.js) · [隐藏播放页](../app/src/sound.html) |
| 主题与翻译 | 共用 CSS 变量定义颜色和明暗主题，窗口可加载各自的样式。前端页面和 Rust 托盘文案使用同一组语言资源 | [基础样式](../app/src/css/base.css) · [休息样式](../app/src/css/break.css) · [语言文件](../app/src/i18n/) · [Rust 翻译入口](../app/src-tauri/src/i18n.rs) |

前后端通信使用 Tauri IPC。JS 端的 `invoke` 用于调用 Rust 命令并取得返回值，比如通过 `get_settings` 读取设置。`listen` 用于订阅 Rust 主动发送的事件，比如通过 `break-ending` 启动收尾动画。Rust 在 `generate_handler!` 中注册命令，窗口可用的 Tauri 权限由 capability 配置声明。[JS 通信封装](../app/src/js/api.js) · [命令注册](../app/src-tauri/src/lib.rs) · [窗口权限](../app/src-tauri/capabilities/default.json)

## 3. Rust 核心与平台适配

| 模块 | 职责与采用的技术 |
| --- | --- |
| [engine.rs](../app/src-tauri/src/engine.rs) | 工作与休息倒计时、计划休息、智能暂停、专注周期和提醒调度。它决定何时开始或结束一次休息，窗口和通知由主模块操作。 |
| [lib.rs](../app/src-tauri/src/lib.rs) · [cli.rs](../app/src-tauri/src/cli.rs) | 主模块连接计时引擎、窗口和系统托盘，并注册单实例、深链接、全局快捷键、自启动、通知、更新六个 Tauri 插件。命令行参数及 `yonder://` 链接经解析后复用相应的动作处理逻辑。 |
| [platform.rs](../app/src-tauri/src/platform.rs) · [monitors.rs](../app/src-tauri/src/monitors.rs) · [wayland_idle.rs](../app/src-tauri/src/wayland_idle.rs) | 平台代码采集空闲、全屏、进程和屏幕信息，进程扫描使用 `sysinfo`。显示器的矩形匹配和坐标换算集中在几何模块，Wayland 空闲监听有单独实现。 |
| [evening.rs](../app/src-tauri/src/evening.rs) · [gamma.rs](../app/src-tauri/src/gamma.rs) | 前者根据时间表和色温计算滤镜强度，后者通过各平台显示接口应用或恢复色彩曲线。 |
| [media.rs](../app/src-tauri/src/media.rs) · [haptics.rs](../app/src-tauri/src/haptics.rs) | 媒体模块记录本次休息暂停了哪些播放器，结束时按记录恢复。触感模块在支持 Force Touch 的 Mac 上通过 AppKit 产生反馈。 |
| [上游基线的 updates.rs](https://github.com/RMoura98/yonder/blob/a25a10461323c104cb67564bc5f0a01db7c566f0/app/src-tauri/src/updates.rs) | 上游用 `ureq` 向 GitHub Releases 查询版本，并由 Tauri updater 下载、验签。Yonder LAN Sync 自用版已停用内置更新。 |

三个桌面平台共用前端页面与计时引擎。系统 WebView 和原生接口随编译目标选择，部分功能还取决于桌面环境。[Rust 依赖清单](../app/src-tauri/Cargo.toml) · [依赖锁文件](../app/src-tauri/Cargo.lock)

| 平台 | 页面渲染 | 代表性原生能力 |
| --- | --- | --- |
| macOS | WKWebView（WebKit） | CoreGraphics 读取输入空闲时间并控制显示色彩曲线，`xcap` 截图，AppleScript 控制 Music 和 Spotify。 |
| Windows | WebView2 | Win32 读取最近输入时间，`xcap` 截图，WinRT 系统媒体会话接口控制播放。 |
| Linux | WebKitGTK | X11 使用 `x11rb` 截图并通过 RandR 调整色彩曲线。Wayland 可通过桌面门户截图，当前晚间滤镜在 Wayland 会话下不可用。媒体控制使用可选的 `playerctl`。 |

## 4. 设置、统计与本机文件

Rust 使用 `serde` 和 `serde_json` 读写本地 JSON 文件，使用 `chrono` 处理本地日期和时间。Tauri 按操作系统提供配置、数据和日志目录，各文件的实际路径在启动时统一构造。[路径定义与初始化](../app/src-tauri/src/lib.rs)

| 所在目录 | 文件 | 保存的内容 |
| --- | --- | --- |
| 应用配置目录 | `settings.json` | 用户偏好，包括休息节奏、提醒和外观。设置结构、默认值及旧配置迁移见 [settings.rs](../app/src-tauri/src/settings.rs)。 |
| 应用数据目录 | `stats.json` | 按本地日期累计的屏幕使用秒数、已休息及跳过次数、提醒次数等。见 [stats.rs](../app/src-tauri/src/stats.rs)。 |
| 应用数据目录 | `state.json` | 用于短时间重启后恢复的部分计时状态，如已工作秒数、推迟时长与暂停状态。正在显示的休息窗口不会从快照重建。见 [SavedState 定义](../app/src-tauri/src/engine.rs)。 |
| 应用数据目录 | `background.txt`、`break-theme.css`、`sounds/` | 分别保存用户自选背景、自定义休息页 CSS 和导入的声音。见 [资源读写命令](../app/src-tauri/src/lib.rs)。 |
| 应用日志目录（dev） | `yonder.log` 及轮转文件 | 记录运行与诊断信息。局域网同步日志包含连接变化、倒计时回退与恢复。release 构建排除日志写入和诊断实现。见 [logger.rs](../app/src-tauri/src/logger.rs)。 |

## 5. 构建、测试与分发

| 环节 | 当前项目的做法 | 依据 |
| --- | --- | --- |
| Rust 与 Tauri | Rust edition 2021。Cargo 锁定 Tauri Rust 库 **2.12.7**，npm 锁定构建工具 Tauri CLI **2.12.6**。 | [Cargo 清单](../app/src-tauri/Cargo.toml) · [Cargo 锁文件](../app/src-tauri/Cargo.lock) · [npm 锁文件](../app/package-lock.json) |
| 本机 macOS 工具链 | 依赖脚本选择 **Rust 1.97.1**、**Node.js 24.22.3** 和系统 macOS SDK/Clang。脚本优先复用已安装的对应版本，缺少时单独安装，再按项目锁文件获取依赖。 | [install-dev-deps.sh](../scripts/install-dev-deps.sh) |
| 本机 macOS 构建 | 运行 `./scripts/build-app.sh` 可在菜单选择 dev 或 release。dev 生成 debug 配置的 `.app`，release 跳过 App 包签名。两者都使用 `app/src-tauri/target/macos-local/build/`，Cargo 按架构和配置复用产物，默认启用增量编译。 | [build-app.sh](../scripts/build-app.sh) |
| 测试 | Rust 的单元测试覆盖计时状态机、专注周期和平台辅助逻辑等。前端用 Node 内置的 `node:test` 验证统计与导出计算。窗口、托盘和系统权限等行为按项目约定做实机验证。 | [引擎测试](../app/src-tauri/src/engine_tests.rs) · [专注测试](../app/src-tauri/src/engine_focus_tests.rs) · [JS 统计测试](../app/src/js/stats-logic.test.mjs) · [项目验证约定](../AGENTS.md) |
| 发布与官网 | GitHub Actions 使用 Node.js 20 和 Rust stable 构建 Windows、macOS Universal 和 Linux 安装包。`website/` 是独立的静态 HTML/CSS/JS 官网，由 GitHub Pages 部署。Homebrew、AUR 和 Flatpak 的分发文件另存于仓库中。 | [发布工作流](../.github/workflows/release.yml) · [官网](../website/) · [Pages 工作流](../.github/workflows/pages.yml) · [Homebrew](../Casks/yonder.rb) · [Linux 打包](../packaging/) |
