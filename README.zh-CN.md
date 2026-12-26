# 憩眺（Expanse）

[English](README.md)

<p align="center">
  <img src="app/src-tauri/icons/icon.png" width="200" alt="憩眺 App 图标">
</p>

**憩眺（Expanse）是一款适用于 macOS 和 Windows 的免费开源 LookAway 平替。** 支持 20-20-20 护眼休息、长休息、坐姿和眨眼提醒。换一台电脑可以接着计时，也可以直接从菜单栏或系统托盘调整下一次休息。

[下载憩眺](https://github.com/Dump-hack/expanse/releases) · [多设备局域网共享组](#多设备局域网共享组) · [托盘卡片](#菜单栏与系统托盘卡片) · [v1.0.2 更新日志](docs/CHANGELOG-v1.0.2.md)

> **共享组升级提示**　v1.0.2 和 v1.0.1 无法互相同步。升级时，请把组内所有 Mac 和 Windows 电脑一起更新到 v1.0.2。

## 多设备局域网共享组

**最多 21 台电脑用同一套休息计时。** 在任意一台 Mac 或 Windows 电脑上创建共享组，同一局域网内的其他电脑粘贴邀请即可加入。从 Mac 换到 Windows 时，可以接着当前的工作或休息周期，并查看同一份共享统计。

<p align="center">
  <img src="media/readme/device-sync-zh.webp" width="960" alt="设备同步页显示 4 台电脑中有 3 台在线，以及邀请按钮和各设备的连接状态。">
</p>

<details>
<summary>查看深色主题的设备同步页</summary>

<p align="center">
  <img src="media/readme/device-sync-zh-dark.webp" width="960" alt="深色主题的设备同步页，显示 4 台电脑中有 3 台在线，以及邀请按钮和设备列表。">
</p>

</details>

主机可以单独邀请或移除设备。某台设备断网时，其余在线设备继续同步。断线设备在本机续计，恢复与主机的连接后会自动回组。[查看共享组设置步骤](#连接设备)

## 菜单栏与系统托盘卡片

**不用打开设置，就能查看和调整下一次休息。** 在 macOS 菜单栏或 Windows 系统托盘中左键单击憩眺图标，即可打开卡片。再次单击或按 Esc 收起卡片，双击打开设置，右键单击打开快捷菜单。macOS 27.x 会按系统设置的双击速度识别操作。

使用共享组时，卡片会显示在线人数、重连状态，以及断线后是否切到本机计时。

<p align="center">
  <img src="media/readme/tray-zh.webp" width="1080" alt="深色托盘卡片，左侧显示休息倒计时和「立即休息」按钮，中间是今日屏幕评分与统计，右侧是月历评分。">
</p>

<details>
<summary>查看浅色主题的托盘卡片</summary>

<p align="center">
  <img src="media/readme/tray-zh-light.webp" width="1080" alt="浅色托盘卡片，左侧显示休息倒计时和「立即休息」按钮，中间是今日屏幕评分与统计，右侧是月历评分。">
</p>

</details>

- **当前**查看倒计时，可立即休息、加时 1／5／15 分钟、暂停、跳过或开始专注会话。
- **统计**查看今日屏幕评分、休息达成率和屏幕时间。
- **月历**从统计页打开，按月份浏览每天的屏幕评分。

预告卡片出现前，托盘的「立即休息」会开始一次手动短休息。卡片显示期间，从任一入口都可以提前开始这次计划休息，长休息和专注休息会保留原定时长。两处的加时按钮都会保留剩余时间，例如还剩 55 秒时点「+5 分」，倒计时变为 5 分 55 秒。

*截图使用简体中文界面，设备名称和活动数据均为示例。*

## 与 Yonder 和 LookAway 对比

| 功能 | Expanse | [原版 Yonder 1.0.13](https://github.com/RMoura98/yonder/blob/v1.0.13/README.md) | [LookAway 2.5.2](https://lookaway.com/changelog/) |
| --- | --- | --- | --- |
| 价格 | **免费**，含多设备局域网协同 | 免费 | 官网独立版一次性购买，[单台 19 美元，双台 29 美元](https://lookaway.com/pricing/) |
| 源码 | **开源（MIT）** | 开源（MIT） | 闭源 |
| Windows | 建议至少使用 **Windows 10 1809**（x64 或 ARM64），以支持休息时自动暂停音视频。两个版本均已在 Windows 11 ARM64 上通过启动测试，Windows 10 尚未实测。 | Windows 10 和 11 | [即将推出](https://lookaway.com/pricing/) |
| Linux | 暂无发布版本 | AppImage、DEB、RPM | — |
| macOS | 构建目标为 Apple 芯片 11.0+、Intel 10.15+，已在 Apple 芯片 Mac 上测试 macOS 15.7.3 和 27.3 的部分功能 | 10.15 Catalina 及以上 | [13 Ventura 及以上](https://lookaway.com/) |
| 休息计时与排程 | 短休息、周期性长休息、固定时间休息、办公时间、提前提醒 | 短休息、周期性长休息、固定时间休息、办公时间、提前提醒 | 短休息、周期性长休息、固定时间休息、办公时间、提前提醒。[设置指南](https://lookaway.com/docs/setting-up/) · [固定时间休息](https://lookaway.com/docs/planned-breaks/) |
| 分屏休息 | 支持 macOS，截取桌面需要录屏权限 | Windows、macOS 10.15+、Linux | [macOS 26 Tahoe 及以上](https://lookaway.com/blog/2026/11/18/lookaway-25-custom-reminders-and-a-break-that-splits-your-screen/) |
| 自定义声音、图片、渐变和文案 | 自定义声音、图片和文案，另有渐变预设和自定义 CSS | 支持 | 支持 |
| 健康提醒 | 坐姿、眨眼和最多 5 个自定义提醒 | 坐姿、眨眼和最多 5 个自定义提醒 | 坐姿、眨眼和最多 5 个自定义提醒。[LookAway 2.5](https://lookaway.com/blog/2026/11/18/lookaway-25-custom-reminders-and-a-break-that-splits-your-screen/) |
| 自动化 | 深度链接、命令行、休息事件脚本和全局快捷键 | `yonder://` 链接、命令行、休息事件脚本和全局快捷键 | Siri、专注模式过滤条件和全局快捷键。[快捷指令与 AppleScript](https://lookaway.com/docs/automations/) |
| macOS 智能暂停 | 检测麦克风和摄像头、全屏、屏幕镜像、录屏及指定 App | 检测麦克风和摄像头、全屏、屏幕镜像、录屏及指定 App | 会议、视频播放、全屏、录屏及指定 App。[智能暂停](https://lookaway.com/docs/high-engagement/) |
| 统计 | 每日屏幕评分、屏幕时间、休息记录、每周对比、连续达标天数、年度热力图，支持 CSV / Markdown / JSON 导出 | 每日屏幕评分、屏幕时间、休息记录、每周对比、连续达标天数、年度热力图，支持 CSV / Markdown / JSON 导出 | 屏幕评分、屏幕时间、休息记录，以及按 App 和网站统计的用量。[统计说明](https://lookaway.com/docs/stats/) |
| iPhone / iPad 配套应用 | — | — | [LookAway Mirror](https://lookaway.com/docs/mobile-sync/) |
| macOS 分发 | 自签名 DMG。[首次打开说明](#首次打开憩眺) | macOS 公证待完成（[#6](https://github.com/RMoura98/yonder/issues/6)） | 官网 DMG、Homebrew、Mac App Store 和 Setapp。[安装指南](https://lookaway.com/docs/installation/) |
| **多设备局域网协同** | **最多 21 台 Mac 和 Windows 电脑共享工作与休息计时及统计**，断线时在本机续计，恢复后自动回组 | 每台设备独立计时，统计保存在本机。 | 通过互联网把 Mac 的休息同步到 iPhone 或 iPad。[LookAway Mirror](https://lookaway.com/docs/mobile-sync/) |
| **完整托盘卡片** | 一张菜单栏卡片内有**「当前」、详细统计和月历**，并可用 **+1、+5、+15 分钟**延长下一次休息的倒计时。 | 基础托盘弹窗显示倒计时、今日概览和快捷操作。 | [Quick Look](https://lookaway.com/blog/2026/04/07/lookaway-20-screen-score-liquid-glass-and-more/) 显示当前时段、屏幕评分和快捷操作。 |

## 在 Mac 上看视频时继续计时

用**哔哩哔哩 macOS 客户端**看视频时，即使长时间不碰键盘和鼠标，憩眺也可以继续计算屏幕使用时间。暂停视频或最小化播放窗口后，憩眺会重新根据键鼠操作判断你是否离开。

这项实验性功能默认关闭，目前仅支持上述客户端。在「设置 → 屏幕休息 → 更多」中开启「观看视频时保持活跃（实验性功能）」，按提示为憩眺授予辅助功能权限。

共享组会同步这个开关。只要一台 Mac 检测到可见的视频正在播放，全组就会继续计时。每台用来看视频的 Mac 都需要单独授权。

## 主要功能

- 可选全屏休息、轻柔遮罩或通知提醒。也可以设置休息的跳过难度，或在休息开始时锁定 Mac。
- 专注会话可以与护眼休息同时运行。两次休息时间接近时，憩眺可以合并提醒，只打断一次。
- 为眨眼、坐姿、喝水等提醒分别设置「保持显示直到完成」。单项动画播完后，开启的会保留图形和下方的「完成」按钮，关闭的会自动消失。在 Mac 上点击「完成」或眨眼笑脸时，设置窗口会留在后台。
- 多个新提醒按到期顺序各播放一次。开启「合并到期的提醒」后，至少两项待处理时才显示汇总卡。未开启保持显示的项目在卡片上停留 5 秒。关闭合并时，动画播完后依次处理需要点击「完成」的项目。
- 支持用 `expanse://pause/30`、`expanse://resume` 等链接控制休息计时。
- 支持简体中文和英文界面。英文名为 **Expanse**。

## 从源码构建

### 构建 macOS 应用

在 Mac 上安装 Xcode 命令行工具（`xcode-select --install`），并确认可以运行 `python3`。想在本机试用憩眺，可以在「终端」执行以下命令。

```sh
git clone https://github.com/Dump-hack/expanse.git
cd expanse
./scripts/install-dev-deps.sh
./scripts/build-app.sh dev
```

依赖安装脚本会查找或安装项目指定版本的 Node.js 和 Rust，并下载依赖。构建完成后，按终端输出的路径打开 `Expanse.app`。以后在仓库根目录运行 `./scripts/build-app.sh dev` 即可重新构建。需要同时生成 DMG 时，运行 `./scripts/build-app.sh dev-dmg`。

### 选择构建和打包方式

在仓库根目录直接运行 `./scripts/build-app.sh` 打开交互菜单。菜单和签名交互提示固定使用英文。输入选项编号并按回车，输入 `q` 退出。

| 目标 | 菜单选项 |
| --- | --- |
| macOS 开发版 | **1** 构建应用，**3** 构建应用并打包 DMG |
| macOS 签名正式版 | **2** 构建并签名，**4** 将已有签名应用打包为 DMG，**5** 构建、签名并打包 DMG |
| Windows 开发版安装包 | **9** 构建 x64，**10** 构建 ARM64，**11** 两种架构都构建 |
| Windows 正式版安装包 | **6** 构建 x64，**7** 构建 ARM64，**8** 两种架构都构建 |

**构建 macOS 签名正式版**需要先在钥匙串中准备好代码签名身份。如需同时构建 Apple 芯片和 Intel 两个版本，先运行 `./scripts/install-dev-deps.sh --release-targets`，再选择 **2** 或 **5**，在询问目标架构时输入 `both`。[签名与打包指南](docs/RELEASE.md#构建和打包)

**Windows 安装包**由 Mac 交叉编译生成。使用选项 **6–11** 前，先配置 Windows 对应的 Rust 编译目标、`cargo-xwin`、LLVM、LLD 和 NSIS。[Windows 构建环境配置](CONTRIBUTING.md#build-windows-arm64-and-x64-installers-on-macos)

要直接构建 Windows 开发版安装包，运行 `./scripts/build-windows-cross.sh x64 dev` 或 `./scripts/build-windows-cross.sh arm64 dev`。构建完成后，终端会打印 `.exe` 的路径。开发版安装包默认保存在 `app/src-tauri/target/<target>/debug/bundle/nsis/`，正式版保存在 `app/src-tauri/target/<target>/release/bundle/nsis/`。

每次构建 Windows 安装包时，脚本还会在仓库根目录的 `dist/` 下新建归档目录，目录名包含版本号、`dev` 或 `release` 和时间戳。选项 **8** 和 **11** 会把两种架构的安装包及 `SHA256SUMS.txt` 放在同一目录。终端会打印每个安装包的归档路径。

### 构建提示语言

构建进度和结果默认使用 macOS「系统设置 → 通用 → 语言与地区」中排在首位的语言。读取不到系统设置时，脚本依次检查 `LC_ALL`、`LC_MESSAGES` 和 `LANG`。不支持的语言默认使用英文。菜单和交互提示始终使用英文，技术诊断详情及 Cargo、npm 等工具的输出保留原文。

如果只想让本次 macOS 开发版构建显示英文提示，可以运行以下命令。

```sh
EXPANSE_BUILD_LANG=en ./scripts/build-app.sh dev
```

将 `en` 换成 `zh`（简体中文）、`ja`（日语）、`de`（德语）、`fr`（法语）、`es`（西班牙语）或 `pt`（葡萄牙语）即可切换语言。去掉末尾的 `dev` 可以打开菜单，选定构建方式后，进度和结果会使用指定的语言。

### 更新应用版本号（可选）

沿用仓库中的版本号时可以跳过这一步。需要修改版本号时，请在**构建前**从仓库根目录运行以下命令，将示例中的 `1.0.3` 换成目标版本号。

```sh
python3 scripts/sync-app-version.py 1.0.3
python3 scripts/sync-app-version.py --check
```

第一条命令同步更新 npm 和 Rust 的项目清单及锁文件。第二条命令只检查版本是否一致。macOS 和 Windows 构建前都会自动执行这项检查。如果已经手动修改了 `app/package.json`，运行不带参数的 `python3 scripts/sync-app-version.py` 即可同步其余文件。修改后重新构建，应用和安装包才会使用新版本号。[版本号更新指南](docs/APP-VERSION.md)

## 连接设备

1. 将各台电脑接入同一局域网。在负责共享计时的电脑上打开「设置 → 设备同步」，选择「创建多设备共享组」。憩眺会推荐局域网地址并使用默认端口 17685。设备名称、监听地址和端口可在「高级设置」中修改。
2. 在主机上点击「复制邀请」。在每台待加入的电脑上选择「加入多设备共享组」，粘贴邀请并提交。如果旧版主机只提供 IP 地址和连接密钥，可展开「手动输入 IP 地址和连接密钥」。
3. 添加下一台设备时，在主机上点击「生成邀请」，复制新邀请。每条邀请 5 分钟内有效，只能使用一次。主机最多可接入 20 台客户端，撤销单台设备的授权时，其余设备继续同步。

## macOS 发行签名

憩眺的本地发行流程复用同一自签名身份。安装包未经 Apple 公证，首次打开可能被 Gatekeeper 拦截。[本地发行指南](docs/RELEASE.md)

### 首次打开憩眺

下载对应芯片的 DMG，核对发布说明中的 SHA-256，再把 `Expanse.app` 拖进「应用程序」。升级时请先退出旧版，再用已校验的新版替换。[官方发行页](https://github.com/Dump-hack/expanse/releases)

如果 macOS 因无法验证开发者而拦截已安装的憩眺，可在「终端」运行以下命令，清除这份应用的下载隔离标记并打开它。

```bash
xattr -dr com.apple.quarantine "/Applications/Expanse.app"
open "/Applications/Expanse.app"
```

如果仍收到提示，先尝试打开一次憩眺，再到「系统设置 → 隐私与安全性」选择「仍要打开」。校验值不一致或 macOS 报告恶意软件时，请停止打开。[Apple 支持](https://support.apple.com/zh-cn/102445)

## 参与贡献与许可证

开发和测试方法见 [CONTRIBUTING.md](CONTRIBUTING.md)。遇到问题可以提交到 [GitHub Issues](https://github.com/Dump-hack/expanse/issues)。

憩眺基于 [Yonder 1.0.13](https://github.com/RMoura98/yonder)，感谢 Yonder 贡献者开发原版。代码采用 [MIT 许可证](LICENSE) 发布。[Material Symbols](https://fonts.google.com/icons) 图标采用 Apache 2.0 许可证。
